# Saved games

With `BLACK_SAVE_DIR`, what a game writes stays on disk and is still there when it is opened again. Without that variable everything lives in memory, as before. It is Black's own folder, one per game. If it cannot be used, the game does not start: that is preferable to playing without saving.

| Variable | Effect |
| --- | --- |
| `BLACK_USER_FILES` | The `drive_c/users/steamuser` folder of the prefix, where DroidDeck keeps the saved games. If it does not exist, Black creates it. |
| `BLACK_SAVE_DIR` | Black's folder for this game, with an absolute path. |
| `BLACK_SAVE_SHARED=0` | Work with a private copy instead of the prefix's saved games. |

## Shared or with a private copy

- **Private copy.** With `BLACK_SAVE_SHARED=0`, or without `BLACK_USER_FILES`. The first time, the user folder, `Public` and `ProgramData` of the prefix are copied to `files/`. From then on Black never looks at the prefix again or modifies it. Progress made later in DroidDeck does not show up in Black, nor the other way around.
- **Shared (default).** The game uses the same files as DroidDeck, with their names, dates and letter case. What is saved in one carries on in the other, and Steam Cloud uploads it. `BLACK_SAVE_DIR` is still needed for the journal and the backups. If the game is opened in Black before in DroidDeck, Black creates the user folder and Proton keeps what it finds when preparing the prefix. What was saved earlier with a private copy stays in `files/`, but is not merged.

Black and DroidDeck must not have the same game open at the same time with shared saved games.

## What is saved

The user folders, `C:\Users\Public`, `C:\ProgramData` and what the game writes next to its executable. `AppData\Local\Temp`, `.log` files, `C:\Windows` and `Program Files` stay in memory. With a private copy, changing or deleting an installed file only affects `files/game`. With shared saved games it changes the installed file, as in DroidDeck, with a prior backup.

Not included in this version:

- **The Steam Cloud file API** (`ISteamRemoteStorage::FileWrite`). Black does not have it.
- **Writing through a mapped file.** Only read mapping is supported.

The user part of the Windows registry (`HKEY_CURRENT_USER`), where games such as those using Unity's `PlayerPrefs` keep settings or progress, is kept in `user.reg` inside `BLACK_SAVE_DIR`, in the format Wine uses. Keys the game creates as volatile are left out. The prefix's own `user.reg` is only read. If another program wrote it later than Black's, it wins.

## How it gets to disk

The game works with the copy in memory. When a file is closed, moved, replaced or deleted, its final state is passed to the `black-saves` thread, which shares the bytes without copying them.

1. Changes that arrive together form a group. It ends after 50 ms without changes or at 250 ms.
2. New files are written whole to `staged/`.
3. What is going to be replaced is copied to `backups/`.
4. `journal` notes the remaining steps, with a checksum.
5. Each file changes through a `rename` and at the end the journal is deleted.

If the process dies before step 4, the previous saved game remains. If it dies afterwards, the next startup finishes the group. Deleting a saved game and renaming its replacement fall in the same group when they happen back to back. What was saved in roughly the last 250 ms may be lost with a forced close, and then the previous version remains. On SIGTERM or a process fault, Black waits up to two seconds for pending work to finish.

A file that the game keeps open is saved when it has gone 5 s without changes, 1 s if it called `FlushFileBuffers`, or after a minute. Since it may be half-written, the previous version is always backed up first.

With a full disk the previous saved game is kept and it retries every two seconds. With less than 32 MB free, creating or truncating a saved game returns `ERROR_DISK_FULL` so that the game knows.

Paths are walked without following symbolic links. A `..` does not leave the folders in the table.

## Backups

`backups/<place>/<file path>/` keeps a copy before the first change of each session, and also if another program changed the file in the meantime. The name is a sequence number and the date.

- `.first`: the first version Black found. It is never deleted.
- `.copy`: the last five, or one if it is larger than 16 MB.
- `.unsaved`: something Black could not put in place, for example because another program saved first.

To recover a saved game, close the game and copy the chosen version over the original file.

## Tests

```sh
tools/mac-build --test
tools/check-saves
BLACK_TEST_SAVES=shared tools/steam-test ...
```

The unit tests cut a group at each of its steps and check that either the previous one or the new one remains whole. `tools/check-saves` runs an x64 program that saves nonstop, kills it at random moments and checks the saved games on opening it again, in both modes. On the tablet, `BLACK_TEST_SAVES=1` uses a private copy in `/root/.cache/black-saves/<appid>`, and `BLACK_TEST_SAVES=shared` tests the shared mode on a copy of the user folder, next to the previous one. Neither writes to the real prefix.

## Launching through Proton's folders

A launcher that starts Black from a Steam client on Linux has to:

1. Always set `BLACK_SAVE_DIR`, with one folder per game.
2. Set `BLACK_USER_FILES` whenever there is `STEAM_COMPAT_DATA_PATH`. If it is only set when the folder exists, a new game saves into the private copy and its progress does not carry over.
3. For Steam Cloud to upload what is saved in Black, the name the tool is registered under must contain "proton". Otherwise Steam skips the Windows folders of `compatdata`.

A launcher without that client sets the first two and takes care of Steam Cloud itself.
