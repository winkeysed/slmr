//! Тесты на настоящих файлах из `assets`: арт, синхронный текст и настройки.
//!
//! Ни сети, ни звука, ни терминала — только чтение файлов из репозитория. Эти
//! файлы переехали из C++-версии без изменений, поэтому тест заодно проверяет,
//! что порт читает старые данные так же.

use std::path::PathBuf;

use slmm_core::{
    AsciiArt, CONFIG_VERSION, SourceKind, parse_config, parse_lyrics, text_width, write_config,
    write_lyrics,
};

fn assets_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| {
        panic!("не читается файл {}: {error}", path.display());
    })
}

#[test]
fn shipped_art_parses_as_animation() {
    let path = assets_dir().join("ascii-art.txt");
    if !path.is_file() {
        eprintln!(
            "необязательный файл отсутствует, проверка пропущена: {}",
            path.display()
        );
        return;
    }
    let text = read(&path);
    let art = AsciiArt::parse(&text).expect("арт из assets разбирается");

    // Файл собран как анимация из нескольких кадров, а не одна картинка.
    assert!(art.frame_count() >= 2, "кадров: {}", art.frame_count());
    assert!(art.width() > 0);
    assert!(art.height() > 0);

    // Каждый кадр растягивается ровно в запрошенную область.
    for index in 0..art.frame_count() as usize {
        let rows = art.stretched_frame(index, 40, 12);
        assert_eq!(rows.len(), 12);
        for row in rows {
            assert_eq!(text_width(&row), 40);
        }
    }

    // Уменьшение не выходит за максимум и не превращается в пустоту.
    let scaled = art.scaled(60, 20);
    assert!(!scaled.is_empty());
    assert!(scaled.len() <= 20);
    for row in &scaled {
        assert!(text_width(row) <= 60);
    }
}

#[test]
fn shipped_lyrics_parse_and_roundtrip() {
    let directory = assets_dir().join("synced");
    if !directory.is_dir() {
        eprintln!(
            "необязательная папка отсутствует, проверка пропущена: {}",
            directory.display()
        );
        return;
    }
    let mut checked = 0usize;

    for entry in std::fs::read_dir(&directory).expect("папка synced читается") {
        let path = entry.expect("запись папки читается").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("lrc") {
            continue;
        }
        let lyrics = parse_lyrics(&read(&path));

        assert!(
            !lyrics.lines.is_empty(),
            "пустой текст в {}",
            path.display()
        );
        // Строки обязаны идти по времени: на это опираются окно и активная строка.
        assert!(
            lyrics
                .lines
                .windows(2)
                .all(|pair| pair[0].time <= pair[1].time),
            "строки не отсортированы в {}",
            path.display()
        );
        assert!(
            lyrics.lines.iter().all(|line| line.time >= 0),
            "отрицательное время в {}",
            path.display()
        );

        // Запись и повторный разбор не теряют ни времени, ни текста.
        let again = parse_lyrics(&write_lyrics(&lyrics));
        assert_eq!(again.lines.len(), lyrics.lines.len());
        for (before, after) in lyrics.lines.iter().zip(&again.lines) {
            assert_eq!(before, after);
        }
        checked += 1;
    }

    assert!(checked >= 5, "найдено файлов: {checked}");
}

#[test]
fn shipped_config_reads_and_roundtrips() {
    let path = assets_dir().join("config.json");
    if !path.is_file() {
        eprintln!(
            "необязательный файл отсутствует, проверка пропущена: {}",
            path.display()
        );
        return;
    }
    let text = read(&path);
    let config = parse_config(&text).expect("настройки из assets разбираются");

    // Файл записан текущей версией: миграции не меняют ни одного поля.
    assert_eq!(config.version, CONFIG_VERSION);
    assert_eq!(config.volume, 16);
    assert_eq!(config.theme, "mono");
    assert_eq!(config.bar_style, "lines");
    assert!(config.center);
    assert_eq!(config.net.proxy, "http://127.0.0.1:40000");

    // Очередь из сохранения: локальные файлы и внешние треки с состояниями.
    assert_eq!(config.queue.len(), 14);
    assert_eq!(config.queue.selected(), Some(13));
    assert!(
        config
            .queue
            .items()
            .iter()
            .any(|item| item.source == SourceKind::Unknown)
    );
    assert_eq!(
        config.queue.current().map(|item| item.title.as_str()),
        Some("Amotti - Bleed (sped up & bass boosted)")
    );

    // Запись и повторный разбор не теряют ни одного поля: файл идемпотентен.
    let written = write_config(&config);
    let again = parse_config(&written).expect("записанные настройки разбираются");
    assert_eq!(again, config);
}
