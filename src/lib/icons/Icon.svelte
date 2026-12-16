<script lang="ts">
  import { icons, type IconDef, type IconName } from './paths';

  interface Props {
    name: IconName;
    size?: number;
    /** Stroke width at a 24px grid; scales with `size`. */
    weight?: number;
    class?: string;
  }

  let { name, size = 20, weight = 1.75, class: className = '' }: Props = $props();

  // Annotated: `satisfies` preserves each entry's literal type, so the union
  // members that omit `fill`/`circles` would otherwise not expose them.
  const def: IconDef = $derived(icons[name]);
</script>

<svg
  class={className}
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke={def.fill ? 'none' : 'currentColor'}
  stroke-width={weight}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  focusable="false"
>
  {#each def.d as d (d)}
    <path {d} fill={def.fill ? 'currentColor' : 'none'} />
  {/each}
  {#each def.circles ?? [] as c (`${c.cx},${c.cy},${c.r}`)}
    <circle
      cx={c.cx}
      cy={c.cy}
      r={c.r}
      fill={c.fill ? 'currentColor' : 'none'}
      stroke={c.fill ? 'none' : 'currentColor'}
    />
  {/each}
</svg>

<style>
  svg {
    display: block;
    flex: none;
  }
</style>
