<script lang="ts">
  /** Settings: a root list of categories, each drilling into its own page.
   *
   *  The root is a status page as much as a menu — every row carries the values
   *  currently in force, so drilling in is a way to change something you can
   *  already see rather than a way to find out what it is.
   *
   *  The screen is honest about what is not built. Every category here works;
   *  where a page is only partly built, it names what is missing on the page
   *  itself — as DSP does with ReplayGain — rather than being hidden (which
   *  would leave no sign it is coming) or enabled (which would be a lie). */

  import { LANGUAGES, language, t, tn } from '../i18n/index.svelte';
  import PulseMark from '../PulseMark.svelte';
  import ViewToggle from '../ViewToggle.svelte';
  import SettingsNavRow from '../settings/SettingsNavRow.svelte';
  import GeneralPage from './settings/GeneralPage.svelte';
  import LookAndFeelPage from './settings/LookAndFeelPage.svelte';
  import LyricsPage from './settings/LyricsPage.svelte';
  import AudioPage from './settings/AudioPage.svelte';
  import LibraryPage from './settings/LibraryPage.svelte';
  import StreamingPage from './settings/StreamingPage.svelte';
  import DspPage from './settings/DspPage.svelte';
  import VisualizerPage from './settings/VisualizerPage.svelte';
  import CreditsPage from './settings/CreditsPage.svelte';
  import { scanStatusText } from '../ScanStatus.svelte';
  import { regionName } from '../region';
  import { clock } from '../stores/clock.svelte';
  import { settings } from '../stores/settings.svelte';
  import { dsp, presetLabel } from '../stores/dsp.svelte';
  import { player } from '../stores/player.svelte';
  import { library } from '../stores/library.svelte';
  import { ui } from '../stores/ui.svelte';
  import { visualizer } from '../stores/visualizer.svelte';
  import { presetOr } from '../visualizer/presets';
  import { ipc, IpcUnavailableError, type AppInfo } from '../ipc';

  const card = $derived(settings.settingsView === 'grid');

  let info = $state<AppInfo | null>(null);

  $effect(() => {
    ipc
      .appInfo()
      .then((i) => (info = i))
      .catch((e) => {
        if (!(e instanceof IpcUnavailableError)) console.error('app_info failed', e);
      });
  });

  // --- root summaries ------------------------------------------------------
  //
  // Each is one line of the values the category holds, not a description of
  // what it does: the row's title already says that.

  const SKIN_NAMES: Record<string, string> = {
    aurora: 'Aurora',
    deck: 'Deck',
    mono: 'Mono'
  };

  const THEME_NAMES: Record<string, string> = $derived({
    dark: t('theme.dark'),
    light: t('theme.light'),
    system: t('theme.system')
  });

  const generalSummary = $derived(
    [
      LANGUAGES.find((option) => option.id === language())?.name,
      regionName(clock.region, language()),
      settings.nickname
    ]
      .filter(Boolean)
      .join(' · ')
  );

  const lookSummary = $derived.by(() => {
    const parts = [
      SKIN_NAMES[settings.skin] ?? settings.skin,
      THEME_NAMES[settings.theme] ?? settings.theme
    ];
    if (settings.accent !== null) parts.push(t('settings.sum.accent'));
    if (settings.iconColors) parts.push(t('settings.sum.icons'));
    if (settings.density === 'compact') parts.push(t('settings.sum.compact'));
    if (settings.transparency !== 'off') parts.push(t('settings.sum.transparent'));
    return parts.join(' · ');
  });

  /** Where it is actually showing, so a machine that cannot draw it does not
   *  read as though it were. */
  const visualizerSummary = $derived.by(() => {
    const { player: inPlayer, mini, preset, cycle } = settings.visualizer;
    if (!inPlayer && !mini) return t('common.off');
    if (settings.reducedMotion) return t('settings.sum.offMotion');
    if (!visualizer.allowed) return t('settings.sum.noStart');
    const where = inPlayer && mini ? t('settings.sum.playerMini') : inPlayer ? t('settings.sum.player') : t('settings.sum.mini');
    return `${where} · ${cycle === 'off' ? presetOr(preset).title : t('settings.sum.changing')}`;
  });

  const lyricsSummary = $derived.by(() => {
    const sources = settings.lyricsScanEmbedded && settings.lyricsScanSidecar
      ? t('settings.sum.embeddedLrc')
      : settings.lyricsScanEmbedded
        ? t('settings.sum.embeddedOnly')
        : settings.lyricsScanSidecar
          ? '.lrc only'
          : t('settings.sum.scanOff');
    const following = settings.lyricsHighlight ? t('settings.sum.follows') : t('settings.sum.noFollow');
    const opening = settings.lyricsShowByDefault ? t('settings.sum.opensPlayer') : t('settings.sum.onRequest');
    const search = settings.lyricsAutoSearch ? t('settings.sum.autoSearch') : t('settings.sum.localOnly');
    return `${sources} · ${following} · ${opening} · ${search}`;
  });

  /** What the engine actually opened, not what was asked for — the device can
   *  refuse exclusive mode or the source's rate. The Audio page spells the same
   *  truth out in full. */
  const audioSummary = $derived.by(() => {
    const rate = player.deviceRate;
    if (rate === 0) {
      return settings.exclusive || settings.bitPerfect ? t('settings.sum.exclusiveNone') : t('settings.sum.nothingOpen');
    }
    const khz = rate % 1000 === 0 ? rate / 1000 : (rate / 1000).toFixed(1);
    const mode = player.exclusive ? 'exclusive' : 'shared';
    return `${khz} kHz · ${mode}${player.bitPerfect ? ' · bit-perfect' : ''}`;
  });

  /** What the chain is set to, not what it is doing — the player's badge is
   *  the honest account of the consequences. */
  const dspSummary = $derived.by(() => {
    if (dsp.bypassed) return t('dsp.bypassed');
    if (!dsp.enabled) return t('settings.sum.chainOut');
    const parts: string[] = [];
    if (dsp.eqEnabled) parts.push(dsp.preset ? `EQ · ${presetLabel(dsp.preset)}` : t('settings.sum.eqCustom'));
    if (dsp.toneEnabled && (dsp.bassDb !== 0 || dsp.trebleDb !== 0)) parts.push(t('settings.sum.tone'));
    if (dsp.limiter) parts.push(t('settings.sum.limiter'));
    if (dsp.balance !== 0) parts.push(t('settings.sum.balance'));
    if (dsp.stereoExpand !== 0) parts.push(t('settings.sum.width'));
    if (dsp.tempo !== 1) parts.push(`${dsp.tempo.toFixed(2)}x`);
    if (dsp.crossfadeMs > 0) parts.push(t('settings.sum.crossfade', { seconds: (dsp.crossfadeMs / 1000).toFixed(0) }));
    if (dsp.replayGainMode !== 'off') parts.push(`ReplayGain · ${dsp.replayGainMode}`);
    return parts.length === 0 ? t('dsp.nothingEngaged') : parts.join(' · ');
  });

  const librarySummary = $derived.by(() => {
    const scanning = scanStatusText(library.scan);
    if (scanning) return scanning;
    if (settings.folders.length === 0) return t('settings.sum.noFolders');
    if (!library.stats || library.stats.tracks === 0) return t('settings.sum.notIndexed');
    const { tracks, albums } = library.stats;
    return [tn('count.tracks', tracks), tn('count.albums', albums)].join(' · ');
  });

  /** Which streaming pages the sidebar is showing. */
  const streamingSummary = $derived.by(() => {
    const visible = [
      settings.streamingShowDiscover ? t('nav.discover') : null,
      settings.streamingShowRadio ? t('nav.radio') : null,
      settings.streamingShowPodcasts ? t('nav.podcasts') : null,
      settings.streamingShowServers ? t('nav.servers') : null
    ].filter((name) => name !== null);
    return visible.length === 0 ? t('settings.sum.allHidden') : visible.join(' · ');
  });

  // The one scan watcher for this whole screen. It is here rather than on the
  // Library page because this component is mounted for as long as any sub-page
  // is, and `watchScan` hands back a per-caller timer: two of them would poll
  // twice and invalidate the browse caches twice when a scan finished.
  $effect(() => library.watchScan());

  /** Every page opens at its top. The scroller is the shell's and outlives the
   *  page, so a row far down one page would open the next part way through. */
  let root = $state<HTMLElement | null>(null);

  $effect(() => {
    void ui.settingsPage;
    root?.scrollIntoView({ block: 'start' });
  });
</script>

<div class="settings" bind:this={root}>
  <!-- Keyed on the page so navigating replays `rise`: without the key the
       container persists across the branch and the drill-in has no motion
       at all. One keyed wrapper rather than an animation per page. -->
  {#key ui.settingsPage}
    <div class="pane">
      {#if ui.settingsPage === null}
        <header class="head">
          <div>
            <h1>{t('nav.settings')}</h1>
            <p>{t('settings.intro')}</p>
          </div>
          <ViewToggle
            value={settings.settingsView}
            label={t('settings.view')}
            onChange={(view) => settings.setSettingsView(view)}
          />
        </header>

        <nav class="categories" class:grid={card} aria-label={t('settings.categories')}>
          <SettingsNavRow
            {card}
            title={t('general.title')}
            icon="globe"
            summary={generalSummary}
            onOpen={() => ui.openSettingsPage('general')}
          />
          <SettingsNavRow
            {card}
            title={t('look.title')}
            icon="palette"
            summary={lookSummary}
            onOpen={() => ui.openSettingsPage('look')}
          />
          <SettingsNavRow
            {card}
            title={t('viz.title')}
            icon="visualizer"
            summary={visualizerSummary}
            onOpen={() => ui.openSettingsPage('visualizer')}
          />
          <SettingsNavRow
            {card}
            title={t('nav.lyrics')}
            icon="lyrics"
            summary={lyricsSummary}
            onOpen={() => ui.openSettingsPage('lyrics')}
          />
          <SettingsNavRow
            {card}
            title={t('audio.title')}
            icon="speaker"
            summary={audioSummary}
            onOpen={() => ui.openSettingsPage('audio')}
          />
          <SettingsNavRow
            {card}
            title={t('nav.library')}
            icon="library"
            summary={librarySummary}
            onOpen={() => ui.openSettingsPage('library')}
          />
          <SettingsNavRow
            {card}
            title={t('nav.streaming')}
            icon="radio"
            summary={streamingSummary}
            onOpen={() => ui.openSettingsPage('streaming')}
          />
          <SettingsNavRow
            {card}
            title="DSP"
            icon="equalizer"
            summary={dspSummary}
            onOpen={() => ui.openSettingsPage('dsp')}
          />
          <!-- The one row that is not a page: the list is a dialog, so that the
               key for it works from any screen. -->
          <SettingsNavRow
            {card}
            title={t('hotkeys.title')}
            icon="keyboard"
            summary={t('settings.sum.hotkeys')}
            onOpen={() => (ui.hotkeysOpen = true)}
          />
        </nav>

        <footer class="about">
          <!-- Lit from the same setting as the title bar's and the player's, so
               the switch on the Look and Feel page is visibly in force on the
               screen you reach it from. The name is in the line under it. -->
          <span class="mark"><PulseMark size={22} breathing={settings.pulseBreathing} /></span>
          <span>Auvyrix {info?.version ?? ''}</span>
          <span>{t('settings.about')}</span>
        </footer>
      {:else if ui.settingsPage === 'general'}
        <GeneralPage />
      {:else if ui.settingsPage === 'look'}
        <LookAndFeelPage />
      {:else if ui.settingsPage === 'visualizer'}
        <VisualizerPage />
      {:else if ui.settingsPage === 'lyrics'}
        <LyricsPage />
      {:else if ui.settingsPage === 'audio'}
        <AudioPage />
      {:else if ui.settingsPage === 'library'}
        <LibraryPage />
      {:else if ui.settingsPage === 'streaming'}
        <StreamingPage />
      {:else if ui.settingsPage === 'credits'}
        <CreditsPage />
      {:else}
        <DspPage />
      {/if}
    </div>
  {/key}
</div>

<style>
  .settings {
    max-width: 920px;
    margin-inline: auto;
    padding: 26px 28px 40px;
  }

  .pane {
    display: flex;
    flex-direction: column;
    gap: 14px;
    animation: rise var(--t-slow) var(--ease-out);
  }

  @keyframes rise {
    from {
      opacity: 0;
      translate: 0 8px;
    }
    to {
      opacity: 1;
      translate: 0 0;
    }
  }

  .head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
    margin-bottom: 2px;
  }

  h1 {
    font-size: 24px;
  }

  .head p {
    margin: 4px 0 0;
    color: var(--text-muted);
  }

  .categories {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  /* Three across at full width. */
  .categories.grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(210px, 100%), 1fr));
    /* Every row as tall as the tallest. */
    grid-auto-rows: 1fr;
    gap: 12px;
  }

  .about {
    display: flex;
    flex-direction: column;
    /* Centred rather than stretched: the mark is a fixed square and would sit
       against the left edge under the default `stretch`, while the two lines
       of text are centred by `text-align`. */
    align-items: center;
    gap: 2px;
    padding-top: 6px;
    font-size: 11.5px;
    color: var(--text-faint);
    text-align: center;
  }

  .mark {
    display: block;
    margin-bottom: 6px;
  }
</style>
