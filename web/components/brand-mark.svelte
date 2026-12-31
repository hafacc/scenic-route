<script lang="ts">
const { class: className = "" }: { class?: string } = $props();

// Each instance needs its own clip id, since every inline SVG shares the page's ids.
const holeId = $props.id();
const LEAF = "M0 0 C 9 -10, 9 -28, 0 -40 C -9 -28, -9 -10, 0 0 Z";
</script>

<!-- The app icon's leaf compass, in the light or dark theme's colors. -->
<svg
  class={className}
  viewBox="0 0 100 100"
  aria-hidden="true"
  xmlns="http://www.w3.org/2000/svg"
>
  <clipPath id={holeId}>
    <path
      clip-rule="evenodd"
      d="M0 0H100V100H0Z M54 56.8A4 4 0 1 0 46 56.8A4 4 0 1 0 54 56.8Z"
    />
  </clipPath>
  <rect
    width="100"
    height="100"
    rx="22"
    class="fill-[#f3f1e7] dark:fill-[#0d1a14]"
  />
  <g clip-path="url(#{holeId})">
    <g transform="translate(50 56.8)">
      {#each [90, 180, 270] as angle (angle)}
        <path
          class="fill-[#9cc9a9] dark:fill-[#2f6b52]"
          transform="rotate({angle}) scale(0.66)"
          d={LEAF}
        />
      {/each}
      <path class="fill-[#0f5e4f] dark:fill-[#34d399]" d={LEAF} />
    </g>
  </g>
</svg>
