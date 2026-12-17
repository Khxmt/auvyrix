/** Entry point of the mini-player window.
 *
 *  A second Rollup input rather than a route inside the main bundle, so the
 *  mini window loads the components it actually uses; the shared chunks are
 *  split between the two by Rollup. See `vite.config.ts` and
 *  `os::window::build_mini`, which opens `mini.html`.
 */
import { mount } from 'svelte';
import './lib/styles/global.css';
import MiniApp from './MiniApp.svelte';

const target = document.getElementById('app');
if (!target) throw new Error('#app mount point missing from mini.html');

export default mount(MiniApp, { target });
