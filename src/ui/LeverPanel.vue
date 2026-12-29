<script setup>
// The full set of controls, straight from engine/levers.js. Off by default: the quality level
// already chooses good values, and a control left alone keeps following it.
import { computed, ref } from 'vue'
import { LEVERS } from '../engine/levers.js'
import { getQuality } from '../engine/quality.js'
import { app, resetLevers, setLever } from '../store/app.js'

const props = defineProps({ alone: Boolean })
const own = computed(() => app.scan.options.own ?? {})
const changed = computed(() => Object.keys(own.value).length)
const open = ref(changed.value > 0)
const level = computed(() => getQuality(app.scan.quality))
// LiDAR alone skips the photo steps, so only the surface controls do anything there.
const groups = computed(() => {
  const list = LEVERS.filter((l) => !props.alone || ['mesh', 'follow', 'crumbs'].includes(l.id))
  return [...new Set(list.map((l) => l.group))].map((name) => ({ name, levers: list.filter((l) => l.group === name) }))
})
const now = (l) => own.value[l.id] ?? l.get(level.value)
const set = (l, value) => setLever(l.id, value)
const said = (l) => `${now(l)}${l.unit ? ` ${l.unit}` : ''}`
</script>

<template>
  <div class="stack tight">
    <button type="button" class="switch" role="switch" :aria-checked="open" @click="open = !open">
      <span>Show all controls<small class="soft">{{ changed ? `${changed} changed from ${level.label}` : `All follow ${level.label}` }}</small></span>
      <i aria-hidden="true"></i>
    </button>
    <div v-if="open" class="stack">
      <button v-if="changed" type="button" class="button" @click="resetLevers">Put all back to {{ level.label }}</button>
      <fieldset v-for="g in groups" :key="g.name">
        <legend>{{ g.name }}</legend>
        <div v-for="l in g.levers" :key="l.id" class="lever" :class="{ own: own[l.id] !== undefined }">
          <div class="row spread top">
            <label :for="`lever-${l.id}`">{{ l.label }}</label>
            <output v-if="!l.choices && !l.toggle" class="num" :for="`lever-${l.id}`">{{ said(l) }}</output>
          </div>
          <p :id="`about-${l.id}`" class="small soft">{{ l.about }}</p>
          <input v-if="l.toggle" :id="`lever-${l.id}`" type="checkbox" :checked="now(l)" :aria-describedby="`about-${l.id}`" @change="set(l, $event.target.checked)" />
          <select v-else-if="l.choices" :id="`lever-${l.id}`" class="field" :value="now(l)" :aria-describedby="`about-${l.id}`" @change="set(l, $event.target.value)">
            <option v-for="c in l.choices" :key="c.id" :value="c.id">{{ c.name }}</option>
          </select>
          <input v-else :id="`lever-${l.id}`" type="range" :min="l.min" :max="l.max" :step="l.step" :value="now(l)" :aria-valuetext="said(l)" :aria-describedby="`about-${l.id}`" @input="set(l, Number($event.target.value))" />
          <button v-if="own[l.id] !== undefined" type="button" class="back small" :aria-label="`Put ${l.label} back to ${level.label}`" @click="set(l, null)">Back to {{ level.label }}</button>
        </div>
      </fieldset>
    </div>
  </div>
</template>

<style scoped>
.switch { all: unset; box-sizing: border-box; min-height: var(--target); display: flex; justify-content: space-between; align-items: center; gap: var(--s3); cursor: pointer; width: 100%; }
.switch:focus-visible { outline: 3px solid var(--mat); outline-offset: 2px; }
.switch small { display: block; font-size: 0.875rem; }
.switch i { width: 44px; height: 26px; border-radius: 13px; border: 1px solid var(--soft); background: var(--well); position: relative; flex: none; }
.switch i::after { content: ''; position: absolute; top: 3px; left: 3px; width: 18px; height: 18px; border-radius: 50%; background: var(--soft); transition: transform 0.15s; }
.switch[aria-checked='true'] i { background: var(--mat); border-color: var(--mat); }
.switch[aria-checked='true'] i::after { transform: translateX(18px); background: var(--mat-ink); }
@media (prefers-reduced-motion: reduce) { .switch i::after { transition: none; } }
fieldset { display: grid; gap: var(--s4); padding-top: var(--s4); border-top: 1px solid var(--line); }
legend { float: left; width: 100%; font-weight: 650; }
legend + * { clear: both; }
.top { flex-wrap: nowrap; }
label { font-weight: 600; font-size: 0.9375rem; }
.own output { color: var(--mark); font-weight: 650; }
input[type='range'] { width: 100%; height: var(--target); margin: 0; accent-color: var(--mat); }
input[type='checkbox'] { width: 20px; height: 20px; margin: var(--s2) 0; accent-color: var(--mat); }
select { margin-top: var(--s2); }
.back { all: unset; cursor: pointer; color: var(--mat); font-weight: 600; font-size: 0.875rem; min-height: 32px; display: inline-flex; align-items: center; }
.back:focus-visible { outline: 3px solid var(--mat); outline-offset: 2px; }
</style>
