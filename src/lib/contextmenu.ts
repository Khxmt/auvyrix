/** The webview's own right-click menu, cancelled app-wide.
 *
 *  WebView2 answers a right click with "Back", "Reload", "Save as" and
 *  "Print". None of them mean anything in a player: Reload throws away the
 *  session the window is holding, Save as offers to write the page to disk,
 *  and the menu itself is the one thing that gives away that the window is a
 *  browser. Both documents call this — the mini player is a webview too.
 *
 *  Right click is left to the app, not taken from it. This cancels the
 *  *default* menu only, so an element with an `oncontextmenu` of its own still
 *  receives the event and can open a menu of Auvyrix's own in its place. The
 *  listener is registered in the capture phase for that reason: it runs before
 *  the element's, so a handler that stops propagation to keep the event to
 *  itself still gets the native menu suppressed.
 *
 *  `data-native-menu` on an element or any ancestor opts its subtree back in,
 *  for the case where the platform's cut/copy/paste in a text field is worth
 *  more than the quiet. Nothing uses it yet; it is the one escape hatch, so
 *  that opting a field back in is an attribute rather than an edit here.
 *
 *  Devtools are unaffected — F12 opens them in a debug build, which is where
 *  "Inspect" would have been reached from. */
export function suppressNativeContextMenu(): () => void {
  const onContextMenu = (event: MouseEvent) => {
    const target = event.target;
    if (target instanceof Element && target.closest('[data-native-menu]')) return;
    event.preventDefault();
  };

  window.addEventListener('contextmenu', onContextMenu, { capture: true });
  return () => window.removeEventListener('contextmenu', onContextMenu, { capture: true });
}
