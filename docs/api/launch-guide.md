# Running Horizon from another program

The [Launch API](launch.md) describes the command line, optional account session, and exit codes.

## Install the game and resources

Download `horizon-windows-x64.zip` or `horizon-windows-arm64.zip` from this fork's `nightly` release.
Verify the archive against the [signed checksums](../release-flow.md#signed-checksums) and unpack it.

The ZIP includes a matching resource bundle in `resources/` next to `horizon-client.exe`. To use
another compatible bundle, pass its directory with `--resources`. `horizon-resources.json`
belongs at the root of the bundle. One bundle can serve multiple instances.

## Start the game

```powershell
.\horizon-client.exe --launch-api
.\horizon-client.exe --resources RESOURCES --game-dir INSTANCE --home INSTANCE
```

`--launch-api` prints a JSON object containing the supported options. Give each instance a separate
game directory for saves, settings, and packs. To join an online-mode server, supply the
[session JSON](launch.md#the-session-json) through `--session-stdin` or `--session-file`.

Exit code `0` means the game closed normally; `2` means a command-line option was refused.
On `1` or `101`, check stderr for the error and crash report path.

For an update, unpack the new build into a separate directory and use its matching resource bundle.
