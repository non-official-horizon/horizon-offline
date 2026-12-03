#!/usr/bin/env python3
"""Real clients over LAN and direct invitations, with a server-thread host.

Set HORIZON_RELAY_BIN to an external relay executable to also exercise short codes.

Registered with parity.py so changes to the drivers and the game binary select
this integration coverage in CI as well as the deterministic library probes.
"""
import json
import os
from pathlib import Path
import subprocess
import sys

import lab
import test_friends
from integration_env import suite_lock


if __name__ == '__main__':
    relay = os.environ.get('HORIZON_RELAY_BIN')
    if relay and not Path(relay).is_file():
        sys.exit(f'HORIZON_RELAY_BIN is not a file: {relay}')
    subprocess.run(['cargo', 'build', '--locked', '--profile', 'fast', '-p', 'horizon-client', '-p', 'horizon-client-lib',
                    '--bin', 'horizon-client', '--bin', 'horizon-ctl'], cwd=lab.ROOT, check=True)
    metadata = json.loads(subprocess.check_output(
        ['cargo', 'metadata', '--format-version', '1', '--no-deps'], cwd=lab.ROOT, text=True))
    bins = Path(metadata['target_directory']) / 'fast'
    client = 'horizon-client.exe' if os.name == 'nt' else 'horizon-client'
    sys.argv = [sys.argv[0], '--client', str(bins / client), '--baseline',
                *(['--relay', relay] if relay else []),
                *(['--offscreen'] if sys.platform == 'darwin' else [])]
    with suite_lock():
        # The wrapper only selects binaries; test_friends isolates each game
        # through integration_env and lab.game_env.
        test_friends.main()
