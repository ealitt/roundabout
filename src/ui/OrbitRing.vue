<script setup>
// The photos as a ring around the object. The same drawing is used while choosing photos
// and while the cameras are being placed, so it always means one thing: your walk around it.
import { computed } from 'vue'
const props = defineProps({
  items: { type: Array, required: true }, // [{ use }]
  placed: { type: Number, default: null }, // how many cameras are placed, while building
  label: { type: String, required: true },
})
const ticks = computed(() => {
  const n = props.items.length
  const shown = Math.min(n, 180)
  let used = 0
  return Array.from({ length: shown }, (_, i) => {
    const item = props.items[Math.floor((i * n) / shown)]
    if (item.use) used++
    return { angle: (i * 360) / shown, use: item.use, on: props.placed === null ? item.use : item.use && used <= props.placed }
  })
})
const width = computed(() => Math.max(1.1, Math.min(4, 210 / Math.max(1, ticks.value.length))))
</script>

<template>
  <svg viewBox="0 0 200 200" role="img" :aria-label="label" class="ring">
    <line
      v-for="t in ticks" :key="t.angle"
      x1="100" :y1="t.use ? 8 : 15" x2="100" y2="24"
      :stroke-width="width" :transform="`rotate(${t.angle} 100 100)`"
      :class="{ on: t.on, out: !t.use }"
    />
    <foreignObject x="34" y="34" width="132" height="132"><div class="middle"><slot /></div></foreignObject>
  </svg>
</template>

<style scoped>
.ring { width: 100%; max-width: 220px; display: block; }
line { stroke: var(--line); stroke-linecap: round; }
line.on { stroke: var(--mat); }
line.out { stroke: var(--line); }
.middle { height: 100%; display: flex; flex-direction: column; align-items: center; justify-content: center; text-align: center; line-height: 1.2; }
@media (prefers-reduced-motion: no-preference) { line { transition: stroke 0.4s; } }
</style>
