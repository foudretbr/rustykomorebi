# RustyKomorebi

A lightweight native Rust add-on for [rustyfiles](https://github.com/gelenmedya/rustyfiles) that displays [Komorebi](https://github.com/LGUG2Z/komorebi) tiling window manager workspaces as floating HyperGlass pills on each monitor.

## Features

- **Event-driven (zero polling)**: connects once to Komorebi via `komorebic subscribe-pipe` on a single shared Windows named pipe for all monitors.
- **Per-monitor workspace switching**: clicking a workspace pill calls `komorebic focus-monitor-workspace <monitor> <workspace>` without stealing keyboard focus.
- **Follows rustyfiles' `look.json` live**: automatically adapts to theme (`light`, `dark`, `black`), colors, accent color, font family, text size, language, and window material (`glass` via `rf-glass`, `acrylic`, `mica`, `solid`).
- **Draggable & persistent**: drag any monitor's pill bar to reposition it (snaps cleanly to screen edges) or right-click to switch between top-left / bottom-left / quit. Settings are stored in `%APPDATA%\rustykomorebi\settings.json`.
- **Zero network traffic**: communicates only with local Komorebi (`komorebic.exe`).
- **Clean uninstall**: supports `--uninstall` to stop any running instance and unsubscribe its Komorebi pipe.

## License

MIT
