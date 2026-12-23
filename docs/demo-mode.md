# Demo mode (mock injection)

Set `FILEMGRA_DEMO_DIR` to a directory before launching FileMgrA:

- All config (`settings.json`, `network.json`, ...) is read/written inside
  that directory instead of the real user config dir. Real settings are
  never touched, so screenshots/tests need no backup/swap/restore.
- Pre-seed `settings.json` there to preset layout, panes, theme, locale,
  and `shellPanelOpen`; pre-seed `network.json` (e.g. `[]`) for the sidebar.
- Optional `demo.json` describes the scene:
  `{ "terminalCommand": "ipconfig" }` runs that command once in the first
  terminal shell after it opens.
- There is no single-instance lock, so a demo instance can run alongside
  the normal one.

Example (PowerShell):

```powershell
$env:FILEMGRA_DEMO_DIR = "C:\Temp\filemgra-demo-config"
.\filemgra.exe
```

Unset the variable for normal mode; behavior is unchanged.
