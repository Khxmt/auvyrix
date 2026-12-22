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

  import PulseMark from '../PulseMark.svelte';
  import SettingsNavRow from '../settings/SettingsNavRow.svelte';
  import LookAndFeelPage from './settings/LookAndFeelPage.svelte';
  import LyricsPage from './settings/LyricsPage.svelte';
  import AudioPage from './settings/AudioPage.svelte';
  import LibraryPage from './settings/LibraryPage.svelte';
  import StreamingPage from './settings/StreamingPage.svelte';
  import DspPage from './settings/DspPage.svelte';
  import { scanStatusText } from '../ScanStatus.svelte';
  import { settings } from '../stores/settings.svelte';
  import { dsp } from '../stores/dsp.svelte';
  import { player } from '../stores/player.svelte';
  import { library } from '../stores/library.svelte';
  import { ui } from '../stores/ui.svelte';
  import { ipc, IpcUnavailableError, type AppInfo } from '../ipc';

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

  const THEME_NAMES: Record<string, string> = {
    dark: 'Dark',
    light: 'Light',
    system: 'System'
  };

  const lookSummary = $derived.by(() => {
    const parts = [
      SKIN_NAMES[settings.skin] ?? settings.skin,
      THEME_NAMES[settings.theme] ?? settings.theme
    ];
    if (settings.accent !== null) parts.push('custom accent');
    if (settings.iconColors) parts.push('coloured icons');
    if (settings.density === 'compact') parts.push('compact');
    if (settings.transparency !== 'off') parts.push('transparent');
    return parts.join(' · ');
  });

  const lyricsSummary = $derived.by(() => {
    const sources = settings.lyricsScanEmbedded && settings.lyricsScanSidecar
      ? 'Embedded + .lrc'
      : settings.lyricsScanEmbedded
        ? 'Embedded only'
        : settings.lyricsScanSidecar
          ? '.lrc only'
          : 'Scanning off';
    const following = settings.lyricsHighlight ? 'follows the line' : 'no following';
    const opening = settings.lyricsShowByDefault ? 'opens with player' : 'on request';
    const search = settings.lyricsAutoSearch ? 'LRCLIB auto-search' : 'local only';
    return `${sources} · ${following} · ${opening} · ${search}`;
  });

  /** What the engine actually opened, not what was asked for — the device can
   *  refuse exclusive mode or the source's rate. The Audio page spells the same
   *  truth out in full. */
  const audioSummary = $derived.by(() => {
    const rate = player.deviceRate;
    if (rate === 0) {
      return settings.exclusive ? 'Exclusive requested · nothing open' : 'Nothing open';
    }
    const khz = rate % 1000 === 0 ? rate / 1000 : (rate / 1000).toFixed(1);
    const mode = player.exclusive ? 'exclusive' : 'shared';
    return `${khz} kHz · ${mode}${player.bitPerfect ? ' · bit-perfect' : ''}`;
  });

  /** What the chain is set to, not what it is doing — the player's badge is
   *  the honest account of the consequences. */
  const dspSummary = $derived.by(() => {
    if (!dsp.enabled) return 'Chain switched out';
    const parts: string[] = [];
    if (dsp.eqEnabled) parts.push(dsp.preset ? `EQ · ${dsp.preset}` : 'EQ · custom');
    if (dsp.toneEnabled && (dsp.bassDb !== 0 || dsp.trebleDb !== 0)) parts.push('tone');
    if (dsp.limiter) parts.push('limiter');
    if (dsp.balance !== 0) parts.push('balance');
    if (dsp.stereoExpand !== 0) parts.push('width');
    if (dsp.tempo !== 1) parts.push(`${dsp.tempo.toFixed(2)}x`);
    if (dsp.crossfadeMs > 0) parts.push(`crossfade ${(dsp.crossfadeMs / 1000).toFixed(0)}s`);
    if (dsp.replayGainMode !== 'off') parts.push(`ReplayGain · ${dsp.replayGainMode}`);
    return parts.length === 0 ? 'Nothing engaged' : parts.join(' · ');
  });

  const librarySummary = $derived.by(() => {
    const scanning = scanStatusText(library.scan);
    if (scanning) return scanning;
    if (settings.folders.length === 0) return 'No music folders yet';
    if (!library.stats || library.stats.tracks === 0) return 'Nothing indexed yet';
    const { tracks, albums } = library.stats;
    const t = `${tracks} ${tracks === 1 ? 'track' : 'tracks'}`;
    const a = `${albums} ${albums === 1 ? 'album' : 'albums'}`;
    return `${t} · ${a}`;
  });

  /** Which streaming placeholder pages the sidebar is showing. Streaming is
   *  phase 7 and unbuilt, so the shipped answer is "all hidden". */
  const streamingSummary = $derived.by(() => {
    const visible = [
      settings.streamingShowRadio ? 'Radio' : null,
      settings.streamingShowPodcasts ? 'Podcasts' : null,
      settings.streamingShowServers ? 'Servers' : null
    ].filter((name) => name !== null);
    return visible.length === 0 ? 'All hidden from sidebar' : visible.join(' · ');
  });

  // The one scan watcher for this whole screen. It is here rather than on the
  // Library page because this component is mounted for as long as any sub-page
  // is, and `watchScan` hands back a per-caller timer: two of them would poll
  // twice and invalidate the browse caches twice when a scan finished.
  $effect(() => library.watchScan());
</script>

<div class="settings">
  <!-- Keyed on the page so navigating replays `rise`: without the key the
       container persists across the branch and the drill-in has no motion
       at all. One keyed wrapper rather than an animation per page. -->
  {#key ui.settingsPage}
    <div class="pane">
      {#if ui.settingsPage === null}
        <header class="head">
          <h1>Settings</h1>
          <p>Audio output, library, and appearance.</p>
        </header>

        <nav class="categories" aria-label="Settings categories">
          <SettingsNavRow
            title="Look and Feel"
            icon="palette"
            summary={lookSummary}
            onOpen={() => ui.openSettingsPage('look')}
          />
          <SettingsNavRow
            title="Lyrics"
            icon="lyrics"
            summary={lyricsSummary}
            onOpen={() => ui.openSettingsPage('lyrics')}
          />
          <SettingsNavRow
            title="Audio"
            icon="speaker"
            summary={audioSummary}
            onOpen={() => ui.openSettingsPage('audio')}
          />
          <SettingsNavRow
            title="Library"
            icon="library"
            summary={librarySummary}
            onOpen={() => ui.openSettingsPage('library')}
          />
          <SettingsNavRow
            title="Streaming"
            icon="radio"
            summary={streamingSummary}
            onOpen={() => ui.openSettingsPage('streaming')}
          />
          <SettingsNavRow
            title="DSP"
            icon="equalizer"
            summary={dspSummary}
            onOpen={() => ui.openSettingsPage('dsp')}
          />
        </nav>

        <footer class="about">
          <!-- Lit from the same setting as the title bar's and the player's, so
               the switch on the Look and Feel page is visibly in force on the
               screen you reach it from. The name is in the line under it. -->
          <span class="mark"><PulseMark size={22} breathing={settings.pulseBreathing} /></span>
          <span>Auvyrix {info?.version ?? ''}</span>
          <span>GPL-3.0-or-later · an independent clean-room implementation</span>
        </footer>
      {:else if ui.settingsPage === 'look'}
        <LookAndFeelPage />
      {:else if ui.settingsPage === 'lyrics'}
        <LyricsPage />
      {:else if ui.settingsPage === 'audio'}
        <AudioPage />
      {:else if ui.settingsPage === 'library'}
        <LibraryPage />
      {:else if ui.settingsPage === 'streaming'}
        <StreamingPage />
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
