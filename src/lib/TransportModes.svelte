<script lang="ts">
  /** The shuffle and repeat controls, as one component.
   *
   *  Both the now-playing bar and the full player screen show them, and both
   *  drive the same state in `playlist`. One component rather than a copy in
   *  each, so the two surfaces cannot drift into offering different choices —
   *  which is exactly the kind of difference nobody notices until a mode
   *  appears to reset itself by opening the player.
   *
   *  Each button opens a menu rather than cycling: "category" and "this song"
   *  are different enough that a user should not have to press a button twice
   *  to discover which one they are in. */

  import Icon from './icons/Icon.svelte';
  import Menu, { type MenuItem } from './Menu.svelte';
  import { playlist } from './stores/playlist.svelte';
  import type { RepeatMode } from './stores/player.svelte';

  interface Props {
    /** Which button shape to wear. `bar` matches the now-playing bar's
     *  `.tbtn`, `screen` the player's larger `.icon`. */
    variant?: 'bar' | 'screen';
    size?: number;
  }

  let { variant = 'bar', size = 17 }: Props = $props();

  /** Shuffle is two scopes plus off, so it is a mode here even though the
   *  store holds a boolean plus an action: picking `category` replaces the
   *  list, picking `songs` reorders the one already playing. */
  type ShuffleChoice = 'off' | 'songs' | 'category';

  let open = $state<'repeat' | 'shuffle' | null>(null);
  let repeatButton = $state<HTMLButtonElement | undefined>(undefined);
  let shuffleButton = $state<HTMLButtonElement | undefined>(undefined);

  const repeatItems: MenuItem<RepeatMode>[] = [
    { value: 'off', label: 'Repeat off' },
    { value: 'one', label: 'Repeat this song' },
    { value: 'all', label: 'Repeat this category' }
  ];

  const shuffleItems: MenuItem<ShuffleChoice>[] = [
    { value: 'off', label: 'Shuffle off' },
    { value: 'songs', label: 'Shuffle songs' },
    { value: 'category', label: 'Shuffle category' }
  ];

  /** What the shuffle menu shows as current. A library shuffle is still
   *  shuffle-on over a list, so it reads as `songs` once it is playing —
   *  `category` is the action, not a state the list remembers. */
  const shuffleValue = $derived<ShuffleChoice>(playlist.shuffle ? 'songs' : 'off');

  const repeatLabel = $derived(
    playlist.repeat === 'one'
      ? 'Repeat: this song'
      : playlist.repeat === 'all'
        ? 'Repeat: this category'
        : 'Repeat: off'
  );

  function chooseRepeat(mode: RepeatMode) {
    playlist.setRepeat(mode);
    close();
  }

  function chooseShuffle(choice: ShuffleChoice) {
    if (choice === 'category') void playlist.shuffleLibrary();
    else playlist.setShuffle(choice === 'songs');
    close();
  }

  function close() {
    open = null;
  }
</script>

<button
  bind:this={repeatButton}
  class="mode {variant}"
  class:active={playlist.repeat !== 'off'}
  aria-haspopup="menu"
  aria-expanded={open === 'repeat'}
  aria-label={repeatLabel}
  title={repeatLabel}
  onclick={() => (open = open === 'repeat' ? null : 'repeat')}
>
  <Icon name={playlist.repeat === 'one' ? 'repeatOne' : 'repeat'} {size} />
</button>

<button
  bind:this={shuffleButton}
  class="mode {variant}"
  class:active={playlist.shuffle}
  aria-haspopup="menu"
  aria-expanded={open === 'shuffle'}
  aria-label={playlist.shuffle ? 'Shuffle: on' : 'Shuffle: off'}
  title={playlist.shuffle ? 'Shuffle: on' : 'Shuffle: off'}
  onclick={() => (open = open === 'shuffle' ? null : 'shuffle')}
>
  <Icon name="shuffle" {size} />
</button>

{#if open === 'repeat'}
  <Menu
    anchor={repeatButton ?? null}
    items={repeatItems}
    value={playlist.repeat}
    onChoose={chooseRepeat}
    onClose={close}
    label="Repeat mode"
  />
{:else if open === 'shuffle'}
  <Menu
    anchor={shuffleButton ?? null}
    items={shuffleItems}
    value={shuffleValue}
    onChoose={chooseShuffle}
    onClose={close}
    label="Shuffle mode"
  />
{/if}

<style>
  .mode {
    display: grid;
    place-items: center;
    border-radius: var(--ctl-radius);
    background: transparent;
    color: var(--text-faint);
    cursor: pointer;
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out);
  }

  /* Matching the two transports' own button sizes, so these sit in the row
     rather than beside it. */
  .mode.bar {
    width: var(--ctl-size);
    height: var(--ctl-size);
  }

  .mode.screen {
    width: 42px;
    height: 42px;
  }

  .mode:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  /* An engaged mode is the one thing on the transport that is not momentary,
     so it is the one thing that stays coloured. */
  .mode.active {
    color: var(--accent);
  }

  /* Above the menu's dismiss scrim (80) while the menu is open.
     The scrim covers the whole window, this button included, so without this
     a click on an open button would land on the scrim, close the menu, and
     then re-open it as the click resolved onto the button underneath — the
     button would look like it did nothing. Raised, the click reaches the
     button directly and the toggle closes, which is what it looks like it
     should do. It does not overlap the panel (81), which sits clear of it. */
  .mode[aria-expanded='true'] {
    position: relative;
    z-index: 82;
    background: var(--bg-hover);
  }
</style>
