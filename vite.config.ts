import { resolve } from 'node:path';
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { milkdropPresets } from './tools/milkdrop-presets.mjs';

// Tauri serves the frontend from a fixed port and needs a predictable build dir.
export default defineConfig({
  plugins: [svelte(), milkdropPresets()],
  clearScreen: false,
  server: {
    // Bind IPv4 explicitly. Left to default, Vite binds ::1 only, which
    // WebView2 (and Chrome) fail to reach via http://localhost.
    host: '127.0.0.1',
    port: 5273,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] }
  },
  build: {
    target: 'chrome120',
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
    // Two windows, two documents. `mini.html` is what `os::window::build_mini`
    // opens; naming both inputs is what stops Rollup from treating it as dead
    // weight and dropping it from the build.
    rollupOptions: {
      input: {
        main: resolve(import.meta.dirname, 'index.html'),
        mini: resolve(import.meta.dirname, 'mini.html')
      }
    }
  }
});
