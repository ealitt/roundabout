<script setup>
// The log along the bottom, like a terminal: dark in both looks, newest line last.
import { nextTick, onMounted, ref, watch } from 'vue'
import { look } from '../store/look.js'
import { clearLog, lines, logText } from '../store/log.js'
import { download } from '../export/download.js'
import Icon from './Icon.vue'

const box = ref(null)
const said = ref('')
let follow = true
const scrolled = () => (follow = box.value.scrollTop + box.value.clientHeight > box.value.scrollHeight - 24)
const down = () => nextTick(() => follow && box.value && (box.value.scrollTop = box.value.scrollHeight))
onMounted(down)
watch(lines, down)
async function copy() {
  try {
    await navigator.clipboard.writeText(logText())
    said.value = 'Copied'
  } catch {
    said.value = 'Couldn’t copy. Save it instead'
  }
  setTimeout(() => (said.value = ''), 2500)
}
const save = () => download(new File([logText()], 'roundabout-log.txt', { type: 'text/plain' }))
</script>

<template>
  <section class="log" aria-label="Log">
    <header>
      <strong>Log</strong><span class="small" role="status">{{ said }}</span>
      <button class="button quiet only" aria-label="Copy the log" title="Copy the log" @click="copy"><Icon name="copy" /></button>
      <button class="button quiet only" aria-label="Save the log as a file" title="Save the log as a file" @click="save"><Icon name="save" /></button>
      <button class="button quiet only" aria-label="Clear what is shown" title="Clear what is shown" @click="clearLog"><Icon name="trash" /></button>
      <button class="button quiet only" aria-label="Close the log" title="Close the log" @click="look.log = false"><Icon name="close" /></button>
    </header>
    <pre ref="box" tabindex="0" @scroll.passive="scrolled"><span v-for="(l, i) in lines" :key="i" :class="{ loud: l.loud }"><i>{{ l.time }}</i>  {{ l.text }}
</span></pre>
  </section>
</template>

<style scoped>
.log { color-scheme: dark; height: 220px; display: grid; grid-template-rows: auto 1fr; background: #0e1413; color: #c6d4d0; border-top: 1px solid var(--line); min-width: 0; }
header { display: flex; align-items: center; gap: 2px; padding: 2px var(--s2) 0 var(--s4); }
header span { margin-right: auto; padding-left: var(--s3); color: #7f918c; }
.button { min-height: 36px; }
pre { margin: 0; padding: 0 var(--s4) var(--s2); overflow: auto; font: 12px/1.5 ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }
pre:focus-visible { outline-offset: -3px; }
i { font-style: normal; color: #7f918c; }
.loud { color: #f5b54a; }
</style>
