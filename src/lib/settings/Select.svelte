<script lang="ts" generics="T extends string">
  /** A single-choice control for a list that is neither small nor fixed — the
   *  output-device picker, whose entries come from the system and whose names
   *  run long enough to break a segmented control.
   *
   *  A native `<select>` on purpose. WebView2 renders its popup through the OS,
   *  which brings keyboard navigation, type-ahead and the accessibility tree
   *  without reimplementing them, and avoids positioning a custom listbox
   *  inside a frameless window where it would have to escape the scroll
   *  container. Only the closed control is styled; the popup is the platform's. */

  import Icon from '../icons/Icon.svelte';

  interface Option {
    value: T;
    label: string;
  }

  interface Props {
    value: T;
    options: Option[];
    onChange: (value: T) => void;
    /** Names the control for assistive technology. */
    label: string;
    disabled?: boolean;
  }

  let { value, options, onChange, label, disabled = false }: Props = $props();
</script>

<div class="select" class:disabled>
  <select
    {value}
    {disabled}
    aria-label={label}
    onchange={(e) => onChange(e.currentTarget.value as T)}
  >
    {#each options as option (option.value)}
      <option value={option.value}>{option.label}</option>
    {/each}
  </select>
  <span class="chevron" aria-hidden="true"><Icon name="chevronDown" size={13} /></span>
</div>

<style>
  .select {
    position: relative;
    display: inline-flex;
    align-items: center;
    min-width: 0;
    max-width: 320px;
  }

  select {
    appearance: none;
    width: 100%;
    height: var(--ctl-size);
    /* Right padding clears the chevron, which sits over the control. */
    padding: 0 32px 0 11px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
    text-overflow: ellipsis;
    cursor: pointer;
    transition: background var(--t-fast) var(--ease-out);
  }

  select:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  /* The OS popup inherits the page font but not its colours, so the options
     need an explicit pair or they render dark-on-dark in a dark theme. */
  option {
    background: var(--bg-surface);
    color: var(--text);
  }

  .chevron {
    position: absolute;
    right: 10px;
    display: grid;
    place-items: center;
    color: var(--text-faint);
    pointer-events: none;
  }

  .disabled select {
    cursor: default;
    color: var(--text-faint);
  }
</style>
