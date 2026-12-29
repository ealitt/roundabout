<script setup>
// Five levels, one line of plain words about the chosen one, and a time only when this
// device has really run it before.
import { computed } from 'vue'
import { QUALITY_LEVELS, getQuality } from '../engine/quality.js'
import { lastTime } from '../store/app.js'
const model = defineModel({ type: String, required: true })
const level = computed(() => getQuality(model.value))
const time = computed(() => {
  const s = lastTime(model.value)
  if (!s) return null
  return s < 90 ? `About ${Math.max(5, Math.round(s / 5) * 5)} seconds on this device last time` : `About ${Math.round(s / 60)} minutes on this device last time`
})
</script>

<template>
  <fieldset>
    <legend>Quality</legend>
    <div class="levels">
      <label v-for="(q, i) in QUALITY_LEVELS" :key="q.id" :class="{ on: q.id === model }">
        <input v-model="model" type="radio" name="quality" :value="q.id" class="sr" />
        <span class="grain" aria-hidden="true"><i v-for="n in i + 1" :key="n" /></span>
        <span class="word">{{ q.label }}</span>
      </label>
    </div>
    <div class="scale small soft" aria-hidden="true"><span>Fast, rough</span><span>Slow, detailed</span></div>
    <p class="about" aria-live="polite"><strong>{{ level.summary }}.</strong> {{ level.detail }}</p>
    <p v-if="time" class="small soft num">{{ time }}</p>
  </fieldset>
</template>

<style scoped>
legend { font-size: 1.125rem; font-weight: 650; padding: 0; margin-bottom: var(--s3); }
.levels { display: grid; grid-template-columns: repeat(5, 1fr); border: 1px solid var(--soft); border-radius: var(--r1); overflow: hidden; }
label { display: grid; grid-template-rows: 26px auto; align-items: center; justify-items: center; gap: var(--s1); padding: var(--s2) 2px; min-height: 64px; cursor: pointer; background: var(--page); text-align: center; }
label + label { border-left: 1px solid var(--line); }
label:hover { background: var(--well); }
label.on { background: var(--mat); color: var(--mat-ink); }
label:has(:focus-visible) { outline: 3px solid var(--mat); outline-offset: -3px; box-shadow: inset 0 0 0 5px var(--panel); }
.grain { display: flex; align-items: end; gap: 2px; height: 18px; }
.grain i { width: 4px; height: 6px; background: currentColor; border-radius: 1px; opacity: 0.8; }
.grain i:nth-child(2) { height: 9px; }
.grain i:nth-child(3) { height: 12px; }
.grain i:nth-child(4) { height: 15px; }
.grain i:nth-child(5) { height: 18px; }
.word { font-size: 0.8125rem; font-weight: 600; line-height: 1.15; }
.scale { display: flex; justify-content: space-between; margin-top: var(--s1); }
.about { margin-top: var(--s3); }
</style>
