<script lang="ts">
  /** One library: its name and licence, and the text of it when opened.
   *
   *  The text is only in the document while it is open. There are over two
   *  hundred of these on the page, and an Apache licence is 11 KB. */

  import type { Snippet } from 'svelte';
  import Icon from '../icons/Icon.svelte';

  interface Props {
    title: string;
    version?: string;
    license: string;
    description?: string;
    /** What is under the row when it is open. */
    children: Snippet;
  }

  let { title, version = '', license, description, children }: Props = $props();

  let open = $state(false);
  const id = $props.id();
</script>

<div class="credit">
  <button type="button" aria-expanded={open} aria-controls={id} onclick={() => (open = !open)}>
    <span class="text">
      <span class="name">
        {title}
        {#if version}<span class="version">{version}</span>{/if}
      </span>
      {#if description}<span class="description">{description}</span>{/if}
    </span>
    <span class="license">{license}</span>
    <span class="chevron" class:open><Icon name="chevronDown" size={15} /></span>
  </button>
  <div {id} class="detail" hidden={!open}>
    {#if open}{@render children()}{/if}
  </div>
</div>

<style>
  button {
    display: flex;
    align-items: center;
    gap: 14px;
    width: 100%;
    padding: 9px 0;
    text-align: left;
  }

  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .name {
    font-size: 13.5px;
    font-weight: 500;
    overflow-wrap: anywhere;
    transition: color var(--t-fast) var(--ease-out);
  }

  button:hover .name {
    color: var(--accent);
  }

  .version {
    margin-left: 4px;
    font-size: 11.5px;
    font-weight: 400;
    color: var(--text-faint);
  }

  .description {
    max-width: 58ch;
    font-size: 12px;
    color: var(--text-muted);
  }

  .license {
    flex: 0 1 auto;
    max-width: 45%;
    font-size: 11.5px;
    text-align: right;
    color: var(--text-muted);
  }

  .chevron {
    flex: none;
    color: var(--text-faint);
    transition: rotate var(--t-fast) var(--ease-out);
  }

  .chevron.open {
    rotate: 180deg;
  }

  /* The licence goes under the text rather than beside it. The same step the
     nav rail folds at. */
  @media (width < 620px) {
    button {
      flex-wrap: wrap;
      gap: 2px 14px;
    }

    .text {
      flex-basis: calc(100% - 40px);
    }

    .license {
      order: 1;
      flex-basis: 100%;
      max-width: none;
      text-align: left;
    }
  }

  .detail:not([hidden]) {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    padding-bottom: 14px;
  }
</style>
