<script lang="ts">
  /** Who makes Auvyrix, and two ways to support them.
   *
   *  A row of its own shape for the General page: the picture stands where the
   *  other rows have only a name. */

  import { t } from '../i18n/index.svelte';
  import Icon from '../icons/Icon.svelte';
  import { ipc, IpcUnavailableError } from '../ipc';
  import { toast } from '../stores/toast.svelte';
  import BrandMark from './BrandMark.svelte';
  import picture from './profile-pic.jpg';

  /** Shown whole and never shortened: a payment to it cannot be taken back, so
   *  it has to be possible to compare what was pasted with what is here. */
  const SOLANA_ADDRESS = '3JKBQw2CK2kc9dieTYjkrhurBevzJyCH1tERvJkSBBbM';

  const COPIED_MS = 2000;

  let copied = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => () => clearTimeout(timer));

  function openKofi() {
    ipc.creditsOpenPage({ from: 'project', name: 'kofi' }).catch((e) => {
      if (!(e instanceof IpcUnavailableError)) toast.error(t('common.browserFailed'));
    });
  }

  async function copyAddress() {
    try {
      await navigator.clipboard.writeText(SOLANA_ADDRESS);
    } catch (e) {
      console.error('could not copy the Solana address', e);
      toast.error(t('support.copyFailed'));
      return;
    }
    copied = true;
    toast.success(t('support.copied'));
    clearTimeout(timer);
    timer = setTimeout(() => (copied = false), COPIED_MS);
  }
</script>

<div class="support">
  <img src={picture} width="64" height="64" alt="" draggable="false" />

  <div class="text">
    <span class="label">{t('support.title')}</span>
    <span class="description">{t('support.note')}</span>
  </div>

  <button type="button" onclick={openKofi}>
    <BrandMark name="kofi" size={18} />
    {t('support.kofi')}
  </button>

  <div class="solana">
    <BrandMark name="solana" size={16} />
    <span class="chain">Solana</span>
    <code>{SOLANA_ADDRESS}</code>
    <button type="button" aria-label={t('support.copyAddress')} onclick={copyAddress}>
      <Icon name={copied ? 'check' : 'copies'} size={15} />
      {copied ? t('support.copiedShort') : t('support.copy')}
    </button>
  </div>
</div>

<style>
  .support {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px 16px;
    padding: 14px 0;
  }

  /* Square with soft corners: a circle would cut the hair off. */
  img {
    flex: none;
    border-radius: var(--r-md);
    outline: 1px solid var(--border);
    outline-offset: -1px;
  }

  .text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1 1 200px;
    min-width: 0;
  }

  .label {
    font-size: 13.5px;
    font-weight: 500;
  }

  .description {
    font-size: 12px;
    color: var(--text-muted);
    max-width: 58ch;
  }

  .solana {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 10px;
    flex: 1 0 100%;
    min-width: 0;
    padding: 8px 8px 8px 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
  }

  .chain {
    font-size: 12.5px;
    font-weight: 500;
  }

  code {
    flex: 1 1 200px;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--text-muted);
    /* No spaces to break at, and it has to be readable to the last letter. */
    overflow-wrap: anywhere;
    user-select: text;
  }

  button {
    display: inline-flex;
    align-items: center;
    flex: none;
    gap: 8px;
    height: var(--ctl-size);
    padding-inline: 12px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    font-size: 12.5px;
  }

  .solana button {
    height: calc(var(--ctl-size) - 6px);
    background: var(--bg-surface);
  }

  button:hover {
    background: var(--bg-hover);
  }
</style>
