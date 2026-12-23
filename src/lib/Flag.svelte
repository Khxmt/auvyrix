<script lang="ts">
  /** One flag. Decorative: the country or language is always written beside it. */

  import { flagUrl } from './flags';

  interface Props {
    /** ISO country code. */
    region: string;
    /** Width in pixels; the height is two thirds of it. */
    width?: number;
  }

  let { region, width = 24 }: Props = $props();

  const src = $derived(flagUrl(region));
</script>

{#if src}
  <img {src} {width} height={(width * 2) / 3} alt="" loading="lazy" draggable="false" />
{:else}
  <span style:width="{width}px" style:height="{(width * 2) / 3}px"></span>
{/if}

<style>
  img,
  span {
    display: block;
    flex: none;
    border-radius: 2px;
    /* A white flag has to end somewhere on a white card. */
    outline: 1px solid var(--border);
    outline-offset: -1px;
  }
</style>
