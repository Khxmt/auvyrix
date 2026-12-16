<script lang="ts" generics="T extends string">
  /** A single-choice control for a small, fixed set of options.
   *
   *  Implemented as a radio group rather than a row of buttons so that screen
   *  readers announce it as one choice with n options. Roving tabindex: the
   *  group is one tab stop, and arrow keys move between options the way a
   *  native radio group does. */

  interface Option {
    value: T;
    label: string;
  }

  interface Props {
    value: T;
    options: Option[];
    onChange: (value: T) => void;
    /** Names the group for assistive technology. */
    label: string;
  }

  let { value, options, onChange, label }: Props = $props();

  let group: HTMLDivElement;

  const index = $derived(options.findIndex((o) => o.value === value));

  /** Move the selection by `delta`, wrapping, and keep focus on the new option.
   *  Selection follows focus, which is the expected behaviour for a radio group
   *  whose options are all cheap to apply. */
  function move(delta: number) {
    if (options.length === 0) return;
    const next = options[(index + delta + options.length) % options.length];
    if (!next) return;
    onChange(next.value);
    // The newly checked option is the only one in the tab order, so focus it.
    queueMicrotask(() => group?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus());
  }

  function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') move(-1);
    else return;
    e.preventDefault();
  }
</script>

<!-- The keyboard handler sits on the radios, not the group. A radiogroup is a
     composite widget: the roving tabindex makes one radio focusable and the
     group itself is never a tab stop, so a handler up here would never fire. -->
<div bind:this={group} class="segmented" role="radiogroup" aria-label={label}>
  {#each options as option (option.value)}
    <button
      type="button"
      role="radio"
      class="segment"
      class:on={option.value === value}
      aria-checked={option.value === value}
      tabindex={option.value === value ? 0 : -1}
      onclick={() => onChange(option.value)}
      onkeydown={onKeyDown}
    >
      {option.label}
    </button>
  {/each}
</div>

<style>
  .segmented {
    display: inline-flex;
    flex: none;
    padding: 2px;
    gap: 2px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
  }

  .segment {
    padding: 0 12px;
    height: calc(var(--ctl-size) - 8px);
    border-radius: calc(var(--r-sm) - 2px);
    font-size: 12.5px;
    font-weight: 500;
    white-space: nowrap;
    color: var(--text-muted);
    transition:
      background var(--t-fast) var(--ease-out),
      color var(--t-fast) var(--ease-out),
      scale var(--t-fast) var(--ease-spring);
  }

  .segment:hover:not(.on) {
    background: var(--bg-hover);
    color: var(--text);
  }

  .segment:active {
    scale: var(--press-scale);
  }

  .segment.on {
    background: var(--bg-selected);
    color: var(--accent);
  }
</style>
