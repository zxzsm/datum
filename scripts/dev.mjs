// Dev launcher: Tauri dev + WebView2 CDP port for fast agent/UI testing.
// Usage: npm run dev:cdp   (UI files in ui/ are served by Tauri's built-in dev server; no cargo rebuild for UI-only changes)
import { spawn } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const cli = path.join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
const port = process.env.DATUM_CDP_PORT || '9222';
const extra = '--remote-debugging-port=' + port;
const existing = process.env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS || '';
const env = {
  ...process.env,
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: existing.includes('--remote-debugging-port=') ? existing : (existing + ' ' + extra).trim(),
};
const child = spawn(process.execPath, [cli, 'dev', ...process.argv.slice(2)], { cwd: root, stdio: 'inherit', env });
child.on('exit', (code) => process.exit(code ?? 0));
