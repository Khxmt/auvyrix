<script lang="ts">
  /** The 3-dot add-to-playlist key for the now-playing bar and the full
   *  player.
   *
   *  It is a `TransportButton` rather than a hand-styled icon button on
   *  purpose: that component already carries every skin's key face, rim,
   *  press depth and engaged colour, so the button sits beside the transport
   *  and header keys in aurora, deck and mono alike and follows the theme
   *  palette. It opens the same `AddToPlaylistMenu` the queue rows use,
   *  anchored to its own key. */

  import { t } from './i18n/index.svelte';
  import Icon from './icons/Icon.svelte';
  import TransportButton from './player/TransportButton.svelte';
  import AddToPlaylistMenu from './AddToPlaylistMenu.svelte';
  import type { QueueItem } from './ipc';

  interface Props {
    /** The track to add; `null` disables the key when nothing is playing. */
    item: QueueItem | null;
    /** Control size from the shared control tokens, matching neighbouring keys. */
    size?: 'sm' | 'md' | 'lg';
    iconSize?: number;
  }

  let { item, size = 'md', iconSize = 18 }: Props = $props();

  let anchor = $state<HTMLButtonElement | undefined>(undefined);
  let opened = $state<QueueItem | null>(null);

  // Close if the engine moves to another track while the menu is open, so it
  // never adds a song other than the one this key sits beside.
  $effect(() => {
    void item?.path;
    opened = null;
  });

  function toggle() {
    if (opened) {
      opened = null;
      return;
    }
    if (item) opened = item;
  }

  function close() {
    opened = null;
    anchor?.focus();
  }
</script>

<TransportButton
  label={t('playlist.add')}
  {size}
  popup
  expanded={opened !== null}
  disabled={item === null}
  bind:element={anchor}
  onclick={toggle}
>
  <Icon name="more" size={iconSize} />
</TransportButton>

{#if opened}
  <AddToPlaylistMenu
    anchor={anchor ?? null}
    item={opened}
    onClose={close}
    onAdded={() => (opened = null)}
  />
{/if}
