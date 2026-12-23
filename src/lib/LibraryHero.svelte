<script lang="ts">
  /** The banner over the Artists and Genres lists: a few of them picked at
   *  random, sliding past one at a time. Its covers are the listener's own; a
   *  photo found for it takes their place once it has loaded.
   *
   *  The slides wait while somebody is about to use the banner, while nobody
   *  can see it, and for good under reduced motion or once paused. */

  import { cubicInOut } from 'svelte/easing';
  import { fade } from 'svelte/transition';

  import { t, tn } from './i18n/index.svelte';
  import Artwork from './Artwork.svelte';
  import Icon from './icons/Icon.svelte';
  import { ipc, IpcUnavailableError, type Feature, type GroupKind } from './ipc';
  import { heroes } from './stores/heroes.svelte';
  import { library } from './stores/library.svelte';
  import { itemOfTrack, playlist } from './stores/playlist.svelte';
  import { settings } from './stores/settings.svelte';
  import { toast } from './stores/toast.svelte';
  import { ui } from './stores/ui.svelte';
  import { tokenMs } from './tokens';

  interface Props {
    kind: GroupKind;
  }

  let { kind }: Props = $props();

  /** How long each is on screen, in ms. */
  const STAY = 7_000;

  const features = $derived(heroes.featuresOf(kind));
  const index = $derived(heroes.indexOf(kind));
  const feature = $derived(features[index]);
  const name = $derived(feature?.name);
  const photo = $derived(name === undefined ? null : heroes.photoOf(kind, name));

  /** Whether it slides at all, and whether it does just now. */
  const slides = $derived(features.length > 1 && !settings.reducedMotion);
  const following = $derived((index + 1) % Math.max(1, features.length));
  let hovered = $state(false);
  let focused = $state(false);
  let inView = $state(true);
  const running = $derived(
    slides &&
      !heroes.paused &&
      !hovered &&
      !focused &&
      inView &&
      library.selection === null &&
      !ui.playerOpen
  );

  /** Which way the next slide goes: 1 comes in from the right. */
  let direction = $state(1);

  let root = $state<HTMLElement | undefined>();

  $effect(() => (name === undefined ? undefined : heroes.watch(kind, name)));

  // The next one ahead of its turn, so that it slides in with its photo.
  const nextName = $derived(slides && !heroes.paused ? features[following]?.name : undefined);
  $effect(() => (nextName === undefined ? undefined : heroes.watch(kind, nextName)));

  $effect(() => {
    if (!root) return;
    const observer = new IntersectionObserver((entries) => {
      inView = entries.at(-1)?.isIntersecting ?? true;
    });
    observer.observe(root);
    return () => observer.disconnect();
  });

  // Reads what is on screen, so one picked by hand gets its whole time too.
  $effect(() => {
    const next = following;
    if (!running) return;
    const timer = setInterval(() => {
      if (!document.hidden) go(next, 1);
    }, STAY);
    return () => clearInterval(timer);
  });

  function go(to: number, way = to < index ? -1 : 1) {
    direction = way;
    heroes.show(kind, to);
  }

  /** One slide pushing the other out. */
  function push(_: Element, { from }: { from: number }) {
    return {
      duration: tokenMs('--t-slow', 380) * 1.6,
      easing: cubicInOut,
      css: (_t: number, u: number) => `transform: translateX(${u * from * 100}%)`
    };
  }

  /** Focus from a click stays on what was clicked, and is nobody waiting. */
  function onFocusIn(e: FocusEvent) {
    focused = (e.target as HTMLElement).matches(':focus-visible');
  }

  function counts(of: Feature): string {
    const tracks = tn('count.tracks', of.track_count);
    if (of.album_count <= 0) return tracks;
    return tn('count.albumsAndTracks', of.album_count, { tracks });
  }

  async function play(of: Feature) {
    try {
      const tracks = await library.fetchTracks({ kind, name: of.name });
      playlist.playList(of.name, tracks.map(itemOfTrack), 0);
    } catch (e) {
      if (!(e instanceof IpcUnavailableError)) toast.error(t('common.wentWrong'));
    }
  }

  function openPage(of: Feature) {
    ipc.heroOpenPage(kind, of.name).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) toast.error(t('common.browserFailed'));
    });
  }
</script>

{#if feature}
  <section
    class="hero"
    bind:this={root}
    aria-label={t(`library.hero.${kind}`)}
    onpointerenter={() => (hovered = true)}
    onpointerleave={() => (hovered = false)}
    onfocusin={onFocusIn}
    onfocusout={() => (focused = false)}
  >
    {#key `${kind}/${feature.name}`}
      <div class="slide" in:push={{ from: direction }} out:push={{ from: -direction }}>
        <div class="backdrop" aria-hidden="true">
          <Artwork artworkId={feature.artwork_ids[0] ?? null} fill radius="0" fallback={kind} />
        </div>

        <div class="covers" class:away={photo !== null} aria-hidden="true">
          {#each feature.artwork_ids as id, i (id)}
            <div class="cover" style:z-index={-i}><Artwork artworkId={id} fill eager /></div>
          {:else}
            <div class="cover"><Artwork artworkId={null} fill fallback={kind} /></div>
          {/each}
        </div>

        {#if photo}
          <img
            class="photo"
            class:portrait={kind === 'artist'}
            src={photo.url}
            alt=""
            draggable="false"
            in:fade={{ duration: tokenMs('--t-slow', 380) }}
          />
        {/if}

        <div class="scrim" aria-hidden="true"></div>
      </div>
    {/key}

    <div class="words">
      <p class="kicker">{t(`library.hero.${kind}`)}</p>
      {#key feature.name}
        <h2 class="truncate" title={feature.name}>{feature.name}</h2>
        <p class="counts truncate">{counts(feature)}</p>
      {/key}
      <div class="actions">
        <button class="act primary" onclick={() => play(feature)}>
          <Icon name="play" size={14} />
          {t('common.play')}
        </button>
        <button
          class="act"
          onclick={() => void library.openSelection({ kind, name: feature.name })}
        >
          {t('common.view')}
        </button>
        {#if features.length > 1}
          <div class="dots" role="group" aria-label={t(`library.hero.${kind}s`)}>
            {#each features as pick, i (pick.name)}
              <button
                class="dot"
                class:on={pick === feature}
                aria-label={t('library.hero.pickOf', {
                  name: pick.name,
                  number: i + 1,
                  total: features.length
                })}
                aria-current={pick === feature}
                onclick={() => go(i)}
              ></button>
            {/each}
          </div>
        {/if}
        {#if slides}
          <button
            class="hold"
            onclick={() => (heroes.paused = !heroes.paused)}
            title={heroes.paused ? t('library.hero.resume') : t('library.hero.pause')}
            aria-label={heroes.paused ? t('library.hero.resume') : t('library.hero.pause')}
          >
            <Icon name={heroes.paused ? 'play' : 'pause'} size={13} />
          </button>
        {/if}
      </div>
    </div>

    {#if photo}
      <button
        class="credit truncate"
        title={`${photo.title} — ${t('look.bg.openPage')}`}
        onclick={() => openPage(feature)}
      >
        {t('library.hero.credit', { author: photo.author, license: photo.license })}
      </button>
    {/if}
  </section>
{/if}

<style>
  .hero {
    container-type: inline-size;
    position: relative;
    height: 208px;
    margin-bottom: 14px;
    border-radius: var(--r-lg);
    overflow: hidden;
    isolation: isolate;
    background: var(--bg-surface);
  }

  p {
    margin: 0;
  }

  .slide {
    position: absolute;
    inset: 0;
    z-index: -1;
    isolation: isolate;
    overflow: hidden;
    background: linear-gradient(120deg, var(--accent-soft), transparent 70%), var(--bg-surface);
  }

  .backdrop {
    position: absolute;
    inset: -48px;
    z-index: -4;
    filter: blur(38px) saturate(1.3);
    opacity: 0.5;
  }

  .covers {
    position: absolute;
    top: 38px;
    right: 28px;
    z-index: -1;
    isolation: isolate;
    display: flex;
    /* The most used cover is first, at the edge and on top of the others. */
    flex-direction: row-reverse;
    transition: opacity var(--t-slow) var(--ease-out);
  }

  .covers.away {
    opacity: 0;
  }

  .cover {
    position: relative;
    width: 132px;
    height: 132px;
    border-radius: var(--art-radius);
    box-shadow: var(--shadow-2);
  }

  .cover + .cover {
    margin-right: -62px;
  }

  .photo {
    position: absolute;
    inset-block: 0;
    right: 0;
    z-index: -3;
    width: 72%;
    height: 100%;
    object-fit: cover;
    object-position: 50% 45%;
    -webkit-mask-image: linear-gradient(90deg, transparent, black 45%);
    mask-image: linear-gradient(90deg, transparent, black 45%);
  }

  /* Faces are in the upper part of a picture of somebody. */
  .photo.portrait {
    object-position: 50% 24%;
  }

  .scrim {
    position: absolute;
    inset: 0;
    z-index: -2;
    background: linear-gradient(
      90deg,
      color-mix(in oklab, var(--bg-surface) 92%, transparent) 25%,
      color-mix(in oklab, var(--bg-surface) 70%, transparent) 50%,
      transparent 80%
    );
  }

  .words {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 3px;
    width: 56%;
    height: 100%;
    padding-left: 28px;
  }

  .kicker {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--accent);
  }

  h2,
  .counts {
    animation: appear var(--t-slow) var(--ease-out);
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 30px;
    line-height: 1.2;
    color: var(--text);
  }

  .counts {
    font-size: 12.5px;
    color: var(--text-muted);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 14px;
  }

  .act {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: calc(var(--ctl-size) + 4px);
    padding-inline: 14px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    color: var(--text);
    font-size: 12.5px;
  }

  .act:hover {
    background: var(--bg-elevated);
  }

  .act.primary {
    border-color: transparent;
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }

  .dots {
    display: flex;
    margin-left: 6px;
  }

  /* The dot is small and what is clicked is not. */
  .dot {
    width: 20px;
    height: 24px;
    display: grid;
    place-items: center;
  }

  .dot::before {
    content: '';
    width: 7px;
    height: 7px;
    border-radius: var(--r-full);
    background: var(--text);
    opacity: 0.3;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .dot:hover::before {
    opacity: 0.6;
  }

  .dot.on::before {
    opacity: 1;
  }

  .hold {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: var(--r-full);
    color: var(--text-muted);
  }

  .hold:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  /* Over the photo, so it brings its own surface. */
  .credit {
    position: absolute;
    right: 10px;
    bottom: 10px;
    max-width: 40%;
    padding: 3px 8px;
    border-radius: var(--r-sm);
    background: color-mix(in oklab, var(--bg-surface) 82%, transparent);
    font-size: 11px;
    color: var(--text-muted);
  }

  .credit:hover {
    color: var(--text);
    text-decoration: underline;
  }

  .hero :global(:focus-visible) {
    outline-offset: -2px;
  }

  /* A narrow window keeps the name and gives up covers, the least used first. */
  @container (max-width: 760px) {
    .cover:nth-child(n + 3) {
      display: none;
    }
  }

  @container (max-width: 560px) {
    .cover:nth-child(n + 2) {
      display: none;
    }
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
