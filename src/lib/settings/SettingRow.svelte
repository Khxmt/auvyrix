<script lang="ts">
  /** One labelled setting: name and description on the left, control on the right. */

  import type { Snippet } from 'svelte';

  interface Props {
    label: string;
    description?: string;
    /** Lay the control out below the text instead of beside it. For controls
     *  too wide to sit in a column, such as the skin picker. */
    stacked?: boolean;
    children: Snippet;
  }

  let { label, description, stacked = false, children }: Props = $props();
</script>

<div class="row" class:stacked>
  <div class="text">
    <span class="label">{label}</span>
    {#if description}
      <span class="description">{description}</span>
    {/if}
  </div>
  <div class="control">
    {@render children()}
  </div>
</div>

<style>
  /* Wraps rather than squeezes: a control is as wide as its options, so in a
     narrow window it goes under the text — at the start of its line, which is
     what `space-between` does with one item — instead of over it. */
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px 20px;
    padding: 11px 0;
    min-height: var(--row-h);
  }

  .row.stacked {
    flex-flow: column nowrap;
    align-items: stretch;
    gap: 12px;
  }

  .text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    /* The least the text is worth reading at; short of it, the row wraps. */
    flex: 1 1 200px;
    min-width: 0;
  }

  /* In a column the basis above would be a height. */
  .stacked .text {
    flex: none;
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

  .control {
    display: flex;
    justify-content: flex-end;
    min-width: 0;
    max-width: 100%;
  }

  .stacked .control {
    justify-content: stretch;
  }
</style>
