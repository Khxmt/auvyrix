<script lang="ts">
  /** A licence as its owners wrote it. Never translated: it is the wording that
   *  counts. */

  interface Props {
    title: string;
    text: string;
  }

  let { title, text }: Props = $props();
</script>

<!-- Focusable so that the keyboard can scroll it. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<pre tabindex="0" role="region" aria-label={title} lang="en">{text}</pre>

<style>
  pre {
    width: 100%;
    max-height: 280px;
    margin: 0;
    padding: 12px 14px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--bg-base);
    font-size: 11.5px;
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--text-muted);
    user-select: text;
  }
</style>
