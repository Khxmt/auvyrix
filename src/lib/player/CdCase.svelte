<script lang="ts">
  /** Album art as a CD case: the whole cover on the lid, and the disc in the
   *  tray behind it.
   *
   *  Open, the lid stands ajar on its left-hand hinge and the disc is half out
   *  to the right of it. Shut, the same parts lie on top of one another and it
   *  reads as a cover with a spine. The two are one element in two poses, so a
   *  track change is a case closing while another opens.
   *
   *  The scene carries its own `perspective` rather than using the pager's.
   *  The pager fades its covers by `opacity`, and an element with an opacity
   *  flattens the 3D of everything inside it — with the depth supplied from
   *  outside, the lid would lie flat the moment a drag started. */

  import Artwork from '../Artwork.svelte';

  interface Props {
    /** Thumbnail cache key, or null for a track with no art. */
    artworkId: string | null;
    /** Edge of the square this is centred in, in pixels. The disc of an open
     *  case runs a little past it on the right; nothing is taller than it. */
    size: number;
    /** Ajar with the disc out, or shut. */
    open?: boolean;
    /** Whether the disc is turning. The caller decides what playing means. */
    spinning?: boolean;
  }

  let { artworkId, size, open = false, spinning = false }: Props = $props();

  /** The cover's edge. Smaller than the box, because what has to be centred in
   *  it is the case and the half of the disc that is out. */
  const cover = $derived(Math.round(size * 0.86));
</script>

<div class="scene" class:open style:--size="{size}px" style:--c="{cover}px">
  <div class="case">
    <div class="tray"></div>

    <div class="disc">
      <!-- Only the print turns. The hub and the sheen are outside it: a hub
           looks the same at every angle, and the light on a disc stays where
           the lamp is however fast the disc goes. -->
      <div class="turn" class:running={spinning}>
        <Artwork {artworkId} size={cover} fill large radius="50%" />
      </div>
      <div class="sheen"></div>
      <div class="hub"></div>
    </div>

    <div class="lid">
      <div class="spine"></div>
      <Artwork {artworkId} size={cover} large radius="0" />
      <div class="gloss"></div>
    </div>
  </div>
</div>

<style>
  .scene {
    /* The strip of plastic beside the cover, where the hinge is. It is added
       to the cover's width, not taken out of it, so the art is never cropped. */
    --spine: calc(var(--c) * 0.07);
    --w: calc(var(--c) + var(--spine));
    width: var(--size);
    height: var(--size);
    display: grid;
    place-items: center;
    /* Shallow enough that the near edge of the open lid, which the perspective
       enlarges, still comes out no taller than the box. */
    perspective: calc(var(--size) * 4);
  }

  .case {
    position: relative;
    flex: none;
    width: var(--w);
    height: var(--c);
    transform-style: preserve-3d;
    transition: transform var(--t-slow) var(--ease-out);
  }

  /* Turned a little away on the right, so the opening faces the viewer, and
     moved left by half of what the disc adds on the right. */
  .open .case {
    transform: translateX(calc(var(--c) * -0.18)) rotateX(4deg) rotateY(12deg);
  }

  /* --- tray --- */

  .tray {
    position: absolute;
    inset: 0;
    border-radius: var(--r-xs);
    background: linear-gradient(115deg, var(--case-plastic-hi), var(--case-plastic) 45%);
    box-shadow:
      inset 0 0 0 1px var(--case-edge),
      var(--shadow-3);
    transform: translateZ(-6px);
  }

  /* --- disc --- */

  .disc {
    --d: calc(var(--c) * 0.93);
    position: absolute;
    top: calc((var(--c) - var(--d)) / 2);
    left: calc(var(--spine) + (var(--c) - var(--d)) / 2);
    width: var(--d);
    height: var(--d);
    border-radius: 50%;
    box-shadow: var(--shadow-2);
    transform: translateZ(-3px);
    transition: transform var(--t-slow) var(--ease-out);
  }

  .open .disc {
    transform: translateX(calc(var(--c) * 0.47)) translateZ(-3px);
  }

  /* Holed in the middle, out to where the print starts; the hub fills in the
     clear plastic between that and the spindle hole. */
  .turn {
    position: absolute;
    inset: 0;
    mask: radial-gradient(closest-side, transparent 17.5%, #000 18%);
    animation: cd-turn 8s linear infinite;
    animation-play-state: paused;
  }

  /* Paused rather than removed, so the disc stops where it was and picks the
     turn back up from there. */
  .turn.running {
    animation-play-state: running;
  }

  @keyframes cd-turn {
    from {
      rotate: 0deg;
    }
    to {
      rotate: 360deg;
    }
  }

  /* Two opposed glints, as a lamp leaves on a disc, and the bright rim. Over
     them, the shade the lid throws on the half it is standing in front of. */
  .sheen {
    position: absolute;
    inset: 0;
    border-radius: 50%;
    background:
      linear-gradient(
        90deg,
        rgb(var(--shadow-color) / calc(0.6 * var(--shadow-strength))) 42%,
        transparent 64%
      ),
      conic-gradient(
        from 20deg,
        transparent 0deg,
        var(--case-sheen) 28deg,
        transparent 62deg 180deg,
        var(--case-sheen) 208deg,
        transparent 242deg
      );
    box-shadow: inset 0 0 0 1px var(--case-edge);
    mask: radial-gradient(closest-side, transparent 17.5%, #000 18%);
  }

  .hub {
    position: absolute;
    inset: 41%;
    border-radius: 50%;
    background: radial-gradient(
      closest-side,
      transparent 38%,
      var(--case-edge) 40% 46%,
      color-mix(in oklab, var(--case-plastic-hi) 70%, transparent) 48% 88%,
      var(--case-edge) 92%
    );
  }

  /* --- lid --- */

  .lid {
    position: absolute;
    inset: 0;
    display: flex;
    border-radius: var(--r-xs);
    overflow: hidden;
    background: var(--case-plastic);
    box-shadow: var(--shadow-2);
    transform-origin: left center;
    transform: translateZ(2px);
    transition: transform var(--t-slow) var(--ease-out);
  }

  .open .lid {
    transform: translateZ(2px) rotateY(-44deg);
  }

  /* Ridged, the way the hinge side of a jewel case is. */
  .spine {
    flex: none;
    width: var(--spine);
    background:
      repeating-linear-gradient(
        to bottom,
        transparent 0 3px,
        rgb(var(--shadow-color) / 0.35) 3px 4px
      ),
      linear-gradient(90deg, var(--case-plastic-hi), var(--case-plastic));
    box-shadow: inset -1px 0 0 var(--case-edge);
  }

  /* The clear front of the lid: a corner of light, and the edge of it. */
  .gloss {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: linear-gradient(
      118deg,
      color-mix(in oklab, var(--case-sheen) 60%, transparent),
      transparent 34%
    );
    box-shadow: inset 0 0 0 1px var(--case-edge);
  }

  /* The turn is counted in seconds rather than in motion tokens — a token
     collapsed to 1ms would make it a blur, not stop it — so reduced motion is
     honoured here by hand, in both its halves. */
  @media (prefers-reduced-motion: reduce) {
    .turn {
      animation: none;
    }
  }

  :global([data-motion="reduced"]) .turn {
    animation: none;
  }
</style>
