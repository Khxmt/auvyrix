<script lang="ts">
  /** The first thing a listener sees, once: language, region and what to call
   *  them.
   *
   *  Shown in place of the whole app under the title bar, so the window can
   *  still be moved and closed. `aria-modal` is what keeps the hotkeys from
   *  reaching a library that is not on screen (`covered` in `hotkeys.ts`).
   *
   *  The language and the region are the Settings pickers and are stored as they
   *  are chosen. Nothing here has to be answered: each starts on a value that
   *  works, and Skip leaves them there. */

  import { t } from '../i18n/index.svelte';
  import PulseMark from '../PulseMark.svelte';
  import LanguagePicker from '../settings/LanguagePicker.svelte';
  import RegionPicker from '../settings/RegionPicker.svelte';
  import { clock } from '../stores/clock.svelte';
  import { MAX_NICKNAME, settings } from '../stores/settings.svelte';

  let nickname = $state(settings.nickname);

  function finish(event: SubmitEvent) {
    event.preventDefault();
    settings.setNickname(nickname);
    settings.finishSetup();
  }

  const focus = (node: HTMLElement) => node.focus();
</script>

<div
  class="setup"
  role="dialog"
  aria-modal="true"
  aria-labelledby="setup-title"
  tabindex="-1"
  {@attach focus}
>
  <form onsubmit={finish}>
    <header>
      <PulseMark size={44} weight={1.6} breathing={settings.pulseBreathing} />
      <h1 id="setup-title">{t('setup.title')}</h1>
      <p>{t('setup.intro')}</p>
    </header>

    <section>
      <h2>{t('general.language')}</h2>
      <LanguagePicker />
    </section>

    <section>
      <h2>{t('general.region')}</h2>
      <p>{t('setup.regionNote')}</p>
      <RegionPicker />
    </section>

    <section>
      <h2>
        <label for="setup-nickname">{t('general.nickname')}</label>
        <span>{t('setup.optional')}</span>
      </h2>
      <input
        id="setup-nickname"
        type="text"
        maxlength={MAX_NICKNAME}
        spellcheck="false"
        autocomplete="off"
        placeholder={t('general.nicknameHint')}
        bind:value={nickname}
      />
    </section>

    <p class="preview">
      <strong class="truncate">{clock.greetingFor(nickname.trim())}</strong>
      <span>{clock.weekday}, {clock.day} · {clock.time}</span>
    </p>

    <footer>
      <button type="button" class="act" onclick={() => settings.finishSetup()}>
        {t('setup.skip')}
      </button>
      <button type="submit" class="act primary">{t('setup.start')}</button>
    </footer>
  </form>
</div>

<style>
  .setup {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    outline: none;
    background: var(--bg-sunken);
  }

  form {
    display: flex;
    flex-direction: column;
    gap: 20px;
    width: min(520px, 100%);
    /* Centred when there is room, and scrolled from the top when there is not. */
    min-height: 100%;
    justify-content: center;
    margin-inline: auto;
    padding: 28px 20px;
    animation: rise var(--t-slow) var(--ease-out);
  }

  header {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    text-align: center;
  }

  h1 {
    margin-top: 4px;
    font-size: 24px;
  }

  p {
    margin: 0;
    font-size: 12.5px;
    color: var(--text-muted);
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  h2 {
    display: flex;
    align-items: baseline;
    gap: 8px;
    font-size: 13.5px;
  }

  h2 span {
    font-family: var(--font);
    font-size: 12px;
    font-weight: 400;
    letter-spacing: 0;
    color: var(--text-muted);
  }

  input {
    height: 40px;
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-base);
    font-size: 13.5px;
    user-select: text;
  }

  .preview {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 2px 12px;
    padding: 12px;
    border-radius: var(--r-md);
    background: var(--accent-soft);
  }

  .preview strong {
    max-width: 100%;
    font-family: var(--font-display);
    font-size: 15px;
    font-weight: 600;
    color: var(--text);
  }

  footer {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .act {
    height: 38px;
    padding-inline: 18px;
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--bg-surface);
    font-size: 13px;
    font-weight: 500;
    transition: opacity var(--t-fast) var(--ease-out);
  }

  .act:hover {
    opacity: 0.85;
  }

  .primary {
    border-color: transparent;
    background: var(--accent-gradient);
    color: var(--on-accent);
    font-weight: 600;
  }


  /* The smallest window: everything on it at once, down to the last button. */
  @media (height < 700px) {
    form {
      gap: 13px;
      padding-block: 14px;
    }

    header {
      gap: 2px;
    }

    h1 {
      margin-top: 0;
      font-size: 20px;
    }

    section {
      gap: 6px;
    }
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
</style>
