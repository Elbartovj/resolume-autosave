# Resolume AutoSave

**English** · [Français](#français)

Saves your Resolume Arena composition automatically, one second after each change, to a separate
`<composition>_autosave.avc` file next to the original. Small Windows console program written in Rust.

[Download for Windows x64](https://github.com/Elbartovj/resolume-autosave/releases/latest/download/Resolume-AutoSave-x64.zip)

## Quick start

1. In Resolume: Preferences > Webserver, enable **Webserver & REST API** (port 8080).
2. Save your composition once, so that it has a file name.
3. Start `Resolume-AutoSave.exe` and leave the window open. Close it, or press Ctrl + C, to stop.

The program waits for Resolume and reconnects by itself. The executable is unsigned.

## Good to know

- **After an autosave, Resolume shows the `_autosave` file as the current composition.** Its API treats
  saving to another path as a “Save As”. When you press Ctrl + S, the program notices it and saves to the
  original file right away. This only works while the program is running.
- The autosave file is overwritten each time. It is not a version history.
- Clip positions are ignored. Parameters that keep moving for about 15 seconds (LFOs, automation) are
  ignored for the rest of the connection.
- Compositions that were never saved, and the examples in Program Files, are skipped.
- The path of the composition comes from `Documents\Resolume Arena\Preferences\config.xml`.
- Messages in the console are in French. Tested with Resolume Arena 7.29.

## Options

| Option | Effect | Default |
| --- | --- | --- |
| `--port N` | Port of the Resolume web server | 8080 |
| `--host H` | Host | 127.0.0.1 |
| `--debounce MS` | Quiet time before saving | 1000 |
| `--max-wait MS` | Longest wait after a change | 5000 |
| `--ignore TEXT` | Ignore parameters whose path contains TEXT (repeatable) | |
| `--config FILE` | Path of Resolume's `config.xml` | |
| `-v` | Show every change | |

## Build

    cargo build --release

The program is `target\release\resolume_autosave.exe`. Building needs the Windows SDK for the icon.

## Français

Enregistre automatiquement ta composition Resolume Arena, une seconde après chaque changement, dans un
fichier à part `<composition>_autosave.avc`, à côté de l'original.

1. Dans Resolume : Preferences > Webserver, active **Webserver & REST API** (port 8080).
2. Enregistre ta composition une première fois, pour qu'elle ait un nom de fichier.
3. Lance `Resolume-AutoSave.exe` et laisse la fenêtre ouverte. Ferme-la, ou fais Ctrl + C, pour arrêter.

**À savoir :** après un autosave, Resolume affiche le fichier `_autosave` comme composition en cours, car
son API traite cet enregistrement comme un « Enregistrer sous ». Quand tu fais Ctrl + S, le programme le
détecte et enregistre aussitôt dans l'original, à condition d'être encore ouvert. Le fichier autosave est
écrasé à chaque fois : ce n'est pas un historique de versions.

## License

Free and open source software under the [GNU General Public License](LICENSE), version 3 or later (GPL-3.0-or-later). You can use, study, share and change it. Versions you distribute must stay under the same license, with their source code. There is no warranty. The program includes open source Rust libraries: see [THIRD-PARTY.txt](THIRD-PARTY.txt).

Independent project for Resolume Arena.
