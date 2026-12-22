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
   *  to discover which one they are in.
   *
   *  `show` exists because the two modes do not sit together on the transport:
   *  shuffle goes left of Previous and repeat right of Next, so play/pause
   *  ends up in the middle of the row rather than off to one side. They stay
   *  one component anyway — what matters is that the choices and the state
   *  behind them cannot drift, not that the two buttons are adjacent. */

  import Icon from './icons/Icon.svelte';
  import TransportButton from './player/TransportButton.svelte';
  import Menu, { type MenuItem } from './Menu.svelte';
  import { playlist } from './stores/playlist.svelte';
  import { toast } from './stores/toast.svelte';
  import type { RepeatMode } from './stores/player.svelte';

  interface Props {
    /** Which of the two to render. Both surfaces mount this twice, once
     *  either side of the transport, so each side asks for one. */
    show?: 'both' | 'shuffle' | 'repeat';
    /** Glyph size; the key around it is sized by `TransportButton`. */
    size?: number;
  }

  let { show = 'both', size = 17 }: Props = $props();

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
    toast.info(
      mode === 'one'
        ? 'Repeat: this song'
        : mode === 'all'
          ? 'Repeat: this category'
          : 'Repeat: off'
    );
    close();
  }

  async function chooseShuffle(choice: ShuffleChoice) {
    close();
    if (choice === 'category') {
      const result = await playlist.shuffleLibrary();
      if (result === 'ok') toast.success('Shuffled the library');
      else if (result === 'empty') toast.warning('Nothing in the library to shuffle');
      else if (result === 'failed') toast.error('Could not shuffle the library');
      return;
    }
    const on = choice === 'songs';
    playlist.setShuffle(on);
    toast.info(on ? 'Shuffle: songs' : 'Shuffle: off');
  }

  function close() {
    open = null;
  }
</script>

{#if show !== 'repeat'}
  <TransportButton
    bind:element={shuffleButton}
    label={playlist.shuffle ? 'Shuffle: on' : 'Shuffle: off'}
    active={playlist.shuffle}
    popup
    expanded={open === 'shuffle'}
    onclick={() => (open = open === 'shuffle' ? null : 'shuffle')}
  >
    <Icon name="shuffle" {size} />
  </TransportButton>
{/if}

{#if show !== 'shuffle'}
  <TransportButton
    bind:element={repeatButton}
    label={repeatLabel}
    active={playlist.repeat !== 'off'}
    popup
    expanded={open === 'repeat'}
    onclick={() => (open = open === 'repeat' ? null : 'repeat')}
  >
    <Icon name={playlist.repeat === 'one' ? 'repeatOne' : 'repeat'} {size} />
  </TransportButton>
{/if}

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
