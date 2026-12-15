//! Фоновый работник источников. Сеть не останавливает кадр: `main` отправляет
//! запрос, а ответ забирает из очереди событий раз в кадр.
//!
//! Порт `app/source_worker.*` (`reRust.md` §5.7): `std::thread` + каналы вместо
//! мьютекса и `condition_variable`. Разбор ссылок, поиск, тексты и диагностика
//! идут одним потоком, загрузки — другим: скачивание длится минутами, и поиск
//! его не ждёт. Каждое событие несёт номер запроса: устаревшие ответы `main`
//! отбрасывает по номеру.
//!
//! Транспорт и клиент создаются внутри потоков: в поток уходят только
//! настройки (`Clone + Send`), ссылки на состояние `main` туда не попадают.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use slmm_core::{DownloadState, LrcLibConfig, NetConfig, SourceTrack};
use slmm_net::{HttpClient, ReqwestTransport};
use slmm_sources::LrcLib;

use crate::lyrics_store::LyricsStore;
use crate::net_check::{format_net_check, http_settings, make_transport, run_net_check};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceRequest {
    /// повторить запрос, даже если он уже был в этом сеансе.
    Lyrics {
        serial: u64,
        track: SourceTrack,
        audio: Option<PathBuf>,
        force: bool,
    },
    NetCheck {
        serial: u64,
    },
    /// Трек в кэш. Папка задана, имя файла выбирает источник.
    Download {
        serial: u64,
        track: SourceTrack,
        dir: PathBuf,
    },
}

/// Скачанный файл и его состояние: `Ready` или `Preview`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Downloaded {
    pub path: PathBuf,
    pub state: DownloadState,
}

/// Причина неудачи. `unavailable` — трек закрыт (DRM, регион), повтор не поможет.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadFailure {
    pub unavailable: bool,
    pub message: String,
}

impl DownloadFailure {
    fn error(message: impl Into<String>) -> Self {
        Self {
            unavailable: false,
            message: message.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceEvent {
    /// Куда лёг LRC.
    Lyrics {
        serial: u64,
        result: Result<PathBuf, String>,
    },
    /// Отчёт диагностики.
    NetCheck {
        serial: u64,
        result: Result<String, String>,
    },
    /// Загрузка закончилась, ждать больше нечего.
    Downloaded {
        serial: u64,
        result: Result<Downloaded, DownloadFailure>,
    },
}

/// Всё, что нужно потокам. Смена настроек источников = новый воркер.
#[derive(Clone, Debug)]
pub struct WorkerSettings {
    pub net: NetConfig,
    pub lrclib: LrcLibConfig,
    pub lyrics_cache: PathBuf,
}

pub struct SourceWorker {
    jobs: Option<Sender<SourceRequest>>,
    downloads: Option<Sender<SourceRequest>>,
    events: Receiver<SourceEvent>,
    stopping: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl SourceWorker {
    pub fn start(settings: WorkerSettings) -> Self {
        let (event_tx, events) = mpsc::channel();
        let (jobs_tx, jobs_rx) = mpsc::channel();
        let (downloads_tx, downloads_rx) = mpsc::channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::with_capacity(2);

        let job_settings = settings.clone();
        let job_events = event_tx.clone();
        let job_stop = Arc::clone(&stopping);
        if let Ok(handle) = thread::Builder::new()
            .name("slmr-sources".to_owned())
            .spawn(move || run_jobs(&job_settings, &jobs_rx, &job_events, &job_stop))
        {
            threads.push(handle);
        }

        let download_stop = Arc::clone(&stopping);
        if let Ok(handle) = thread::Builder::new()
            .name("slmr-downloads".to_owned())
            .spawn(move || run_downloads(&settings, &downloads_rx, &event_tx, &download_stop))
        {
            threads.push(handle);
        }

        Self {
            jobs: Some(jobs_tx),
            downloads: Some(downloads_tx),
            events,
            stopping,
            threads,
        }
    }

    /// После `stop` запросы молча отбрасываются.
    pub fn submit(&self, request: SourceRequest) {
        let channel = match request {
            SourceRequest::Download { .. } => &self.downloads,
            _ => &self.jobs,
        };
        if let Some(channel) = channel {
            let _ = channel.send(request);
        }
    }

    /// Следующее событие без ожидания.
    pub fn poll(&self) -> Option<SourceEvent> {
        self.events.try_recv().ok()
    }

    /// Очередь сбрасывается, текущий запрос дорабатывает (загрузка бросается
    /// по флагу), потоки завершаются. Повторный вызов ничего не делает.
    pub fn stop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.jobs = None;
        self.downloads = None;
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for SourceWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Сеть через транспорт потока. Не собрался транспорт (неверный прокси) —
/// каждый запрос получает эту ошибку.
fn with_client<T>(
    transport: &mut Result<ReqwestTransport, String>,
    net: &NetConfig,
    work: impl FnOnce(&mut HttpClient<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let transport = transport.as_mut().map_err(|error| error.clone())?;
    let mut client = HttpClient::new(transport, http_settings(net));
    work(&mut client)
}

const LRCLIB_DISABLED: &str = "LRCLIB is disabled in the sources settings";

fn run_jobs(
    settings: &WorkerSettings,
    requests: &Receiver<SourceRequest>,
    events: &Sender<SourceEvent>,
    stopping: &AtomicBool,
) {
    let mut transport = make_transport(&settings.net, true);
    let lrclib = LrcLib::default();
    let mut store = LyricsStore::new(settings.lyrics_cache.clone());

    for request in requests {
        if stopping.load(Ordering::SeqCst) {
            break;
        }
        let event = match request {
            SourceRequest::Lyrics {
                serial,
                track,
                audio,
                force,
            } => {
                let result = if settings.lrclib.enabled {
                    if force {
                        store.forget_requests();
                    }
                    match store.find_local(&track, audio.as_deref()) {
                        Some(found) => Ok(found),
                        None => with_client(&mut transport, &settings.net, |client| {
                            store.ensure(&lrclib, client, &track, audio.as_deref())
                        }),
                    }
                } else {
                    Err(LRCLIB_DISABLED.to_owned())
                };
                SourceEvent::Lyrics { serial, result }
            }
            SourceRequest::NetCheck { serial } => SourceEvent::NetCheck {
                serial,
                result: run_net_check(&settings.net).map(|result| format_net_check(&result)),
            },
            // Загрузки обслуживает свой поток; сюда они не попадают.
            SourceRequest::Download { .. } => continue,
        };
        if events.send(event).is_err() {
            break;
        }
    }
}

fn run_downloads(
    _settings: &WorkerSettings,
    requests: &Receiver<SourceRequest>,
    events: &Sender<SourceEvent>,
    stopping: &Arc<AtomicBool>,
) {
    for request in requests {
        if stopping.load(Ordering::SeqCst) {
            break;
        }
        if let SourceRequest::Download { serial, .. } = request {
            if events
                .send(SourceEvent::Downloaded {
                    serial,
                    result: Err(DownloadFailure::error("No download source is connected")),
                })
                .is_err()
            {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slmm_core::SourceKind;
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    fn settings(dir: &Path) -> WorkerSettings {
        WorkerSettings {
            net: NetConfig::default(),
            lrclib: LrcLibConfig::default(),
            lyrics_cache: dir.join("lyrics"),
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("slmr-worker-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait(worker: &SourceWorker) -> SourceEvent {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(event) = worker.poll() {
                return event;
            }
            assert!(Instant::now() < deadline, "воркер не ответил");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn disabled_sources_answer_with_errors() {
        let dir = temp_dir("disabled");
        let mut config = settings(&dir);
        config.lrclib.enabled = false;
        let worker = SourceWorker::start(config);

        worker.submit(SourceRequest::Lyrics {
            serial: 2,
            track: SourceTrack::default(),
            audio: None,
            force: true,
        });
        assert_eq!(
            wait(&worker),
            SourceEvent::Lyrics {
                serial: 2,
                result: Err(LRCLIB_DISABLED.to_owned())
            }
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lyrics_beside_the_track_need_no_network() {
        let dir = temp_dir("lyrics");
        let audio = dir.join("song.mp3");
        fs::write(dir.join("song.lrc"), "[00:01.00]hello\n").unwrap();
        let worker = SourceWorker::start(settings(&dir));
        worker.submit(SourceRequest::Lyrics {
            serial: 3,
            track: SourceTrack {
                title: "song".to_owned(),
                ..SourceTrack::default()
            },
            audio: Some(audio),
            force: false,
        });
        assert_eq!(
            wait(&worker),
            SourceEvent::Lyrics {
                serial: 3,
                result: Ok(dir.join("song.lrc"))
            }
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unconnected_tracks_are_not_downloaded() {
        let dir = temp_dir("download");
        let worker = SourceWorker::start(settings(&dir));
        worker.submit(SourceRequest::Download {
            serial: 4,
            track: SourceTrack {
                kind: SourceKind::Spotify,
                id: "abc".to_owned(),
                ..SourceTrack::default()
            },
            dir: dir.join("audio"),
        });
        let SourceEvent::Downloaded { serial, result } = wait(&worker) else {
            panic!("ждали Downloaded");
        };
        assert_eq!(serial, 4);
        assert!(!result.unwrap_err().unavailable);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_is_idempotent_and_drops_new_requests() {
        let dir = temp_dir("stop");
        let mut worker = SourceWorker::start(settings(&dir));
        worker.stop();
        worker.stop();
        worker.submit(SourceRequest::NetCheck { serial: 9 });
        thread::sleep(Duration::from_millis(20));
        assert_eq!(worker.poll(), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
