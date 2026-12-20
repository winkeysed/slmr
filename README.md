# slmr

Аудиоплеер с локальной очередью и синхронными LRC-текстами.

Основная версия — `slmr-web`: HTML/CSS/JS-интерфейс в окне Windows. Терминальная версия `slmr` собирается отдельно. Проект основан на [SLMM](https://github.com/winkeysed/SLMM).

## Запуск в Windows

1. Распакуйте `slmr-complete-source.zip`.
2. Запустите `slmr-web.exe`, не отделяя его от `WebView2Loader.dll`.

Нужен Microsoft Edge WebView2 Runtime, который обычно уже установлен на Windows 10/11. Папки `dist` и `assets` для готового exe не нужны: интерфейс и шрифты встроены в программу.

## Веб-плеер

- Локальные аудиофайлы и папки. Последняя папка открывается при запуске без автовоспроизведения, если доступ сохранён.
- Очередь, повтор и перемешивание.
- Тексты `.lrc` и `.txt`: поиск по имени файла, ручная привязка, запрос к LRCLIB и скачивание.
- Переход к строке по клику, сдвиг таймингов и центрирование активной строки.
- `Speed up` — `1.25×`, `Slow down` — `0.8×`; тон меняется вместе со скоростью.
- FX-панель Web Audio, интерактивный визуализатор и полноэкранный режим.
- Четыре темы, настройка размера текста песни и отключение анимаций. Перемотка по спектру и волне с подсказкой строки LRC.

[Запуск в браузере, управление и горячие клавиши](dist/README.md).

## Библиотека Windows

Windows-версия копирует выбранную музыку и тексты в `%APPDATA%\slmr\assets\music` и восстанавливает их при запуске. Выбор папки и перетаскивание используют ту же библиотеку. Найденные через LRCLIB тексты сохраняются рядом с треками как `.lrc` или `.txt`; очистка очереди файлы не удаляет.

Обложка добавляется кликом по значку слева от названия трека. Windows сохраняет JPG, PNG или WebP рядом с треком; изображение с тем же именем или файл `cover`, `folder`, `front` в папке трека подхватывается автоматически.

## Сборка Windows-версии

Нужен Rust stable. Node.js и npm не требуются.

```powershell
cargo build --release -p slmm-webview --locked
copy dist\WebView2Loader.dll target\release\
```

Программа будет в `target/release/slmr-web.exe`.

Для компактной версии выполните `cargo build --profile compact -p slmm-webview --locked` и скопируйте `dist/WebView2Loader.dll` в `target/compact/` рядом с `slmr-web.exe`. Этот профиль оптимизирует размер и завершает процесс при Rust-панике вместо раскрутки стека. Обычный `release` не меняется.

## Проверка

```sh
cargo test --workspace
node --test tests/web-player.test.js
python tests/web-player-browser.py
python tests/web-player-effects.py
python tests/web-player-regressions.py
```

Для последней команды нужны Playwright и Chromium.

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
