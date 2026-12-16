import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Tauri serves the frontend from a fixed port and needs a predictable build dir.
export default defineConfig({
  plugins: [svelte()],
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
    sourcemap: !!process.env.TAURI_ENV_DEBUG
  }
});
