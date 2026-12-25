# slmr

Аудиоплеер с локальной очередью и синхронными LRC-текстами.

Основная версия — `slmr-web`: HTML/CSS/JS-интерфейс в отдельном окне. В Windows он работает через WebView2, в Linux — через WebKitGTK (Wayland и X11). Терминальная версия `slmr` собирается отдельно. Проект основан на [SLMM](https://github.com/winkeysed/SLMM).

## Запуск в Windows

1. Распакуйте `slmr-complete-source.zip`.
2. Запустите `slmr-web.exe`, не отделяя его от `WebView2Loader.dll`.

Нужен Microsoft Edge WebView2 Runtime, который обычно уже установлен на Windows 10/11. Папки `dist` и `assets` для готового exe не нужны: интерфейс и шрифты встроены в программу.

## Запуск в Linux

Нужны WebKitGTK 4.1 и GTK 3 (пакеты для сборки и запуска перечислены ниже). После сборки запустите `./target/release/slmr-web`; бинарник можно скопировать в любое место. Папки `dist` и `assets` рядом с ним не нужны: интерфейс и шрифты встроены в программу.

Окно собирается без системной рамки: заголовок, кнопки и края окна рисует сам интерфейс. В сессии Wayland (KDE Plasma) окно сообщает композитору о клиентских декорациях, поэтому KWin не добавляет вторую строку заголовка, а перетаскивание и изменение размера идут через Wayland. Поддерживается и X11, включая XWayland.

## Веб-плеер

- Локальные аудиофайлы и папки. Перед добавлением открывается окно с названием и исполнителем для каждого трека. Последняя папка открывается при запуске без автовоспроизведения, если доступ сохранён.
- Очередь, повтор и перемешивание.
- Тексты `.lrc` и `.txt`: автоматическое сопоставление по имени файла и поиск в LRCLIB; кнопка «Найти и скачать LRC» ищет текст вручную.
- Переход к строке по клику, сдвиг таймингов и центрирование активной строки.
- `Speed up` — `1.25×`, `Slow down` — `0.8×`; тон меняется вместе со скоростью.
- FX-панель (в приложении звук, эффекты и спектр считает Rust), интерактивный визуализатор и полноэкранный режим с размытой обложкой на фоне.
- Пять тем (включая палитру под обложку текущего трека), девять локальных шрифтов, настройка размера текста песни и отключение анимаций. Перемотка по спектру и волне с подсказкой строки LRC.

[Запуск в браузере, управление и горячие клавиши](dist/README.md).

## Библиотека Windows

Windows-версия копирует выбранную музыку плоско в `%APPDATA%\slmr\assets\music` (без вложенной папки `music`) и восстанавливает её при запуске. Название и исполнитель, отредактированные перед добавлением, попадают в имя файла вида `Название (Исполнитель).mp3`. Тексты `.lrc` и `.txt` хранятся в `%APPDATA%\slmr\assets\music\synced`; после добавления трека плеер сразу пытается найти и скачать LRC через LRCLIB. Выбор папки и перетаскивание используют ту же библиотеку; старые вложенные файлы автоматически переносятся в плоскую структуру. Очистка очереди файлы не удаляет.

Обложка добавляется кликом по значку слева от названия трека. Windows сохраняет JPG, PNG или WebP рядом с треком в `%APPDATA%\slmr\assets\music`. Если обложки нет, она автоматически ищется и скачивается по названию и исполнителю через iTunes Search API, а для русских и малоизвестных треков — через Deezer, Genius и Яндекс Музыку; выбранная вручную обложка имеет приоритет. Изображение с тем же именем или файл `cover`, `folder`, `front` рядом с треком подхватывается автоматически.

## Библиотека Linux

Linux-версия `slmr-web` хранит библиотеку по XDG-путям: `$XDG_DATA_HOME/slmr/assets/music` (если переменная не задана — `~/.local/share/slmr/assets/music`). Треки лежат плоско, тексты `.lrc` и `.txt` — в подпапке `synced`, обложки — рядом с треком. Остальное поведение совпадает с Windows-версией.

## Сборка Windows-версии

Нужен Rust 1.90 или новее (stable). Node.js и npm не требуются.

```powershell
cargo build --release -p slmm-webview --locked
copy dist\WebView2Loader.dll target\release\
```

Программа будет в `target/release/slmr-web.exe`.

Для компактной версии выполните `cargo build --profile compact -p slmm-webview --locked` и скопируйте `dist/WebView2Loader.dll` в `target/compact/` рядом с `slmr-web.exe`. Этот профиль оптимизирует размер и завершает процесс при Rust-панике вместо раскрутки стека. Обычный `release` не меняется.

## Сборка Linux-версии (Arch Linux, Wayland / KDE Plasma)

Нужны Rust 1.90 или новее (`rust` из репозитория или `rustup`) и системные библиотеки. Node.js и npm не требуются.

```sh
sudo pacman -S --needed base-devel rust pkgconf \
  webkit2gtk-4.1 gtk3 libsoup3 alsa-lib dbus
cargo build --release -p slmm-webview --locked
```

Программа будет в `target/release/slmr-web`; копировать `WebView2Loader.dll` не нужно. `alsa-lib` нужен для тестов всего workspace и терминальной версии, `dbus` — для определения системной тёмной темы через портал.

WebKitGTK выводит звук веб-плеера через GStreamer. Часть плагинов уже приходит с `webkit2gtk-4.1`; для MP3/AAC и вывода звука установите полный набор:

```sh
sudo pacman -S --needed gstreamer gst-plugins-base gst-plugins-good \
  gst-plugins-bad gst-plugins-ugly gst-libav gst-plugin-pipewire
```

В KDE Plasma с PipeWire звук обычно уже работает через `pipewire-pulse`/`pipewire-alsa` из стандартной установки; если звука нет, проверьте, что установлены `pipewire-pulse` и `gst-plugin-pipewire`.

Запуск:

```sh
./target/release/slmr-web
```

GDK сам выбирает Wayland при активной сессии Wayland и X11 в остальных случаях. Принудительный запуск через X11/XWayland: `GDK_BACKEND=x11 ./target/release/slmr-web`.

Проверка тестов на Linux:

```sh
cargo test --workspace --locked
```

## Проверка

```sh
cargo test --workspace
node --test tests/web-player.test.js
python tests/web-player-browser.py
python tests/web-player-effects.py
python tests/web-player-regressions.py
```

Для Playwright-тестов нужны Playwright и Chromium.

## Терминальная версия

```sh
cargo build --release -p slmm-app
```

Исполняемый файл: `target/release/slmr.exe` в Windows, `target/release/slmr` в других системах.

```sh
slmr
slmr song.mp3 --lyrics a.lrc
slmr --demo
slmr --net-check
```

`slmr --help` показывает аргументы и пути к файлам. Внутри плеера `H` или `?` открывает список клавиш.

## Лицензия

GPL-3.0-only, как у исходного проекта.
