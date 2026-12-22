<script lang="ts">
  /** One line of text that cycles through several phrases in place.
   *
   *  What the format and device badges need: a badge has room for one fact and
   *  three worth showing — what the file was encoded at, what its samples are,
   *  and which device is playing them. Cycling says all three in the space of
   *  one, which is the only way the footer bar can carry them at all.
   *
   *  **The box never changes size.** Every phrase is rendered, stacked in one
   *  grid cell, and only its opacity and a few pixels of `transform` change —
   *  so the badge is as wide as its longest phrase from the first frame and
   *  the controls beside it never move. Animating the width instead would
   *  relayout the whole bar twice per phrase, which in WebView2 is visible.
   *
   *  Every phrase stays in the accessibility tree: they are all true, and a
   *  screen reader reading "MP3 320 kbps 16-bit · 44.1 kHz Headphones" gets
   *  the badge's whole meaning at once instead of whichever third of it
   *  happened to be visible.
   */

  /** Joins the phrases into one string. The effect below watches *that*
   *  rather than the array, because the engine republishes its snapshot at
   *  ~60 Hz: a parent that rebuilds the array each tick would otherwise
   *  restart the timer 60 times a second and the text would never advance. */
  const SEP = '\u001f';

  interface Props {
    /** The phrases, in the order they appear. Empty strings are dropped, so a
     *  caller can pass a fact it does not have without a branch. */
    items: (string | null | undefined)[];
    /** Seconds each phrase holds before the next replaces it. */
    hold?: number;
    /** Width the text may reach before it is ellipsized, for a caller whose
     *  longest phrase (a device name) would otherwise set the badge's width. */
    maxWidth?: string | null;
    /** Where a phrase shorter than the box sits in it. Centred reads best for
     *  a badge that is nothing but this; `start` for one with a fixed word in
     *  front of it, which a centred value would drift away from. */
    align?: 'center' | 'start';
  }

  let { items, hold = 3.4, maxWidth = null, align = 'center' }: Props = $props();

  const signature = $derived(items.filter((item) => !!item).join(SEP));
  const phrases = $derived(signature === '' ? [] : signature.split(SEP));

  let index = $state(0);

  $effect(() => {
    // Reading the signature, not `phrases`: a primitive, so this re-runs only
    // when the text itself changes.
    const count = signature === '' ? 0 : signature.split(SEP).length;
    index = 0;
    if (count < 2) return;
    const timer = setInterval(() => {
      index = (index + 1) % count;
    }, hold * 1000);
    return () => clearInterval(timer);
  });
</script>

{#if phrases.length > 0}
  <span
    class="cycle"
    style:max-width={maxWidth}
    style:justify-items={align}
    style:text-align={align}
  >
    {#each phrases as phrase, i (phrase)}
      <span class="phrase" class:shown={i === index}>{phrase}</span>
    {/each}
  </span>
{/if}

<style>
  .cycle {
    /* A one-cell grid: every phrase is placed in it, so the box is as wide and
       as tall as the longest one and swapping phrases moves nothing. */
    display: inline-grid;
    grid-template-areas: 'phrase';
    align-items: center;
    /* The box is the longest phrase wide, so a short one is placed in it
       rather than left against the edge with a hole beside it; `align` says
       where. */
    justify-items: center;
    text-align: center;
    min-width: 0;
  }

  .phrase {
    grid-area: phrase;
    /* A grid item that is not stretched is never narrower than its min-content,
       which for `nowrap` text is the whole line. Without this cap a squeezed
       box leaves the phrase at full length, spilling over the badge's border
       and the control beside it instead of ellipsizing. */
    max-width: 100%;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    opacity: 0;
    /* Pixels, not a percentage: the phrases are different widths and a
       percentage would make each one travel a different distance. */
    transform: translateY(5px);
    transition:
      opacity var(--t-med) var(--ease-out),
      transform var(--t-med) var(--ease-out);
  }

  .phrase.shown {
    opacity: 1;
    transform: none;
  }
</style>
