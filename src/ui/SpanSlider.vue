<script setup>
// Two ends of one side of the crop box. Two native sliders share a track, so keyboard and
// screen readers work as usual.
const props = defineProps({ label: String, ends: Array, min: Number, max: Number, low: Number, high: Number })
const emit = defineEmits(['change'])
const gap = () => (props.max - props.min) * 0.02
const set = (e, end) => {
  const v = Number(e.target.value)
  const [low, high] = end === 'low' ? [Math.min(v, props.high - gap()), props.high] : [props.low, Math.max(v, props.low + gap())]
  e.target.value = end === 'low' ? low : high
  emit('change', { low, high })
}
const pct = (v) => ((v - props.min) / (props.max - props.min)) * 100
</script>

<template>
  <div class="span">
    <span class="small">{{ label }}</span>
    <div class="track" :style="{ '--a': `${pct(low)}%`, '--b': `${pct(high)}%` }">
      <input type="range" :min="min" :max="max" step="any" :value="low" :aria-label="`${label}, ${ends[0]}`" @input="set($event, 'low')" />
      <input type="range" :min="min" :max="max" step="any" :value="high" :aria-label="`${label}, ${ends[1]}`" @input="set($event, 'high')" />
    </div>
  </div>
</template>

<style scoped>
.span { display: grid; grid-template-columns: 56px 1fr; align-items: center; gap: var(--s2); }
.track { position: relative; height: var(--target); }
.track::before { content: ''; position: absolute; inset: 20px 0; border-radius: 2px; background: linear-gradient(90deg, var(--line) var(--a), var(--mark) var(--a) var(--b), var(--line) var(--b)); }
input { position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; background: none; pointer-events: none; appearance: none; }
input::-webkit-slider-runnable-track { background: none; }
input::-webkit-slider-thumb { appearance: none; pointer-events: auto; width: 24px; height: 24px; border-radius: 50%; background: var(--panel); border: 3px solid var(--mark); cursor: grab; }
input::-moz-range-thumb { pointer-events: auto; width: 18px; height: 18px; border-radius: 50%; background: var(--panel); border: 3px solid var(--mark); cursor: grab; }
input::-moz-range-track { background: none; }
</style>
