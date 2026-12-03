# Launch API

How to start Horizon directly from a terminal or another program: the options `horizon-client`
takes, the optional account session, and how it exits.

## Overview

| | |
| --- | --- |
| Version | 0.1.0, printed by `horizon-client --launch-api` |
| Level | experimental ([stability.md](stability.md)) |
| Covers | starting `horizon-client`: its options, the session JSON, the exit codes, and the crash report's path |
| Not yet | finding a build (see Not there yet) |

## Guide

The whole way, from picking a build to playing: [launch-guide.md](launch-guide.md). In short:

1. Supply a complete resource bundle for Minecraft 26.3. A Microsoft account
   session is only needed for online-mode servers. Pass that session through `--session-stdin`
   or `--session-file`, never as a command-line argument.
2. Ask the build what it takes: `horizon-client --launch-api` prints JSON with `launch_api` (the version),
   `options` and `content` (which pack formats it loads). Pass only options it lists: any other is
   refused with exit code 2.
3. Start it with a folder per instance:

   ```sh
   horizon-client --resources PREPARED --game-dir INSTANCE --home INSTANCE --width 1280 --height 720
   ```

4. Watch the exit code. On 2, stderr names the refused option (`Horizon: --width: …`). On 1 or 101, the last
   line on stderr names the crash report.

## Reference

[launch-reference.md](launch-reference.md), generated from `crates/horizon-client/src/game/launch_api.rs`: every
option, the `--launch-api` reply and the exit codes.

### The session JSON

The account the game joins online-mode servers with:

```json
{"name": "Alex", "uuid": "069a79f444e94726a5befca90e38aaf5", "access_token": "…", "user_type": "msa", "xuid": "…"}
```

- `name`, `uuid` (with or without dashes) and `access_token` are required; `user_type`, when present, is `msa`;
  `xuid` is optional.
- `--session-stdin`: write the JSON to the game's standard input and close it.
- `--session-file PATH`: a file the game reads once and deletes at once. On Unix its mode must be 0600; a file
  older than two minutes is refused (and deleted).
- A session the game can't read is reported on stderr (`Horizon: not signed in: …`), and online-mode servers
  will refuse the player.

## Resources

Pass the bundle directory containing `horizon-resources.json` with `--resources DIR`.
For a portable install, the default is `resources/` next to `horizon-client.exe`.

## Examples

```sh
horizon-client --launch-api
printf '%s' "$SESSION_JSON" | horizon-client --resources ~/horizon/prepared --game-dir ~/instances/a --session-stdin --fullscreen
```

## Stability

Experimental: the options in the reference, the session JSON, the exit codes and the crash report line may still
change before preview. From preview on, they change only as [stability.md](stability.md) says, and the reference's
test keeps the contract and the code together.

## Not there yet

- **Finding a build:** a signed release index and builds kept longer than seven days.

## Changelog

- 0.1.0 (not released yet, so still one version): `horizon-client`'s `--game-dir`, `--home`, `--player-dir`, `--fullscreen`,
  `--session-stdin`, `--launch-api` (with `content`), and exit code 2 for a refused command line.
