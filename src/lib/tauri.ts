/** True when running inside the Tauri webview rather than a plain browser.
 *  Lets `vite dev` open in a normal browser for pure-UI work. */
export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
