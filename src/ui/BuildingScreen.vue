<script setup>
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import OrbitRing from './OrbitRing.vue'
import { stagesFor } from '../engine/stages.js'
import { getQuality } from '../engine/quality.js'
import { app, depthOnly, levelFor, live, plan, stopBuild, usedCount } from '../store/app.js'
import { NO_VIEW, openView } from './sceneView.js'

const host = ref(null)
const view = shallowRef(null)
const blind = ref(false)
const level = computed(() => getQuality(app.scan.quality))
const stages = computed(() => stagesFor(levelFor(app.scan), depthOnly(app.scan), cuts(app.scan.options)))
// The same test as in engine/build.js.
function cuts({ cutout, still }) {
  return !!still || (!!cutout?.by && cutout.by !== 'off')
}
const now = computed(() => stages.value.findIndex((s) => s.id === app.progress?.stage))
const percent = computed(() => Math.min(99, Math.floor((app.progress?.fraction ?? 0) * 100)))
const used = computed(() => plan.value.filter((p) => p.use))
const alone = depthOnly(app.scan)
const stopping = ref(false)
const clock = ref('')
let timer
onMounted(() => {
  view.value = openView(host.value)
  blind.value = !view.value
  if (live.value) view.value?.setLive(live.value)
  timer = setInterval(() => {
    const s = Math.floor((Date.now() - (app.progress?.startedAt ?? Date.now())) / 1000)
    clock.value = `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
  }, 500)
})
onBeforeUnmount(() => {
  clearInterval(timer)
  view.value?.dispose()
})
watch(live, (l) => l && view.value?.setLive(l))
const stop = () => {
  stopping.value = true
  stopBuild()
}
</script>

<template>
  <div class="panes">
    <div ref="host" class="stage" role="img" aria-label="Points found so far, with a marker for each photo's position">
      <p v-if="blind" class="wait soft"><span class="tell">{{ NO_VIEW }}</span></p>
      <p v-else-if="!live" class="wait soft">{{ alone ? 'Your object appears here once the depth is merged.' : 'Your object appears here once the photos are matched.' }}</p>
    </div>
    <aside class="side stack loose">
      <OrbitRing :items="used" :placed="live?.placed ?? 0" :label="alone ? `${usedCount} depth pictures` : `${live?.placed ?? 0} of ${used.length} photos placed`" class="ring">
        <strong class="count num">{{ percent }}%</strong><span class="small soft num">{{ clock }}</span>
      </OrbitRing>
      <h2 class="sr" aria-live="polite">{{ stages[now]?.label }}</h2>
      <ol class="stages">
        <li v-for="(s, i) in stages" :key="s.id" :class="{ now: i === now, done: i < now }">{{ s.label }}<span v-if="i === now && app.progress.note" class="small soft doing num">{{ app.progress.note }}</span></li>
      </ol>
      <p class="small soft">{{ level.label }} quality. Keep this tab open. Other tabs slow it down.</p>
      <button class="button" :disabled="stopping" @click="stop">{{ stopping ? 'Stopping' : 'Stop' }}</button>
    </aside>
  </div>
</template>

<style scoped>
.panes { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) 360px; }
.stage { position: relative; min-height: 0; background: var(--stage); overflow: hidden; }
.stage :deep(canvas) { position: absolute; inset: 0; touch-action: none; }
.wait { position: absolute; inset: 0; z-index: 1; display: grid; place-items: center; padding: var(--s5); text-align: center; }
.tell { max-width: 26rem; }
.side { padding: var(--s5); border-left: 1px solid var(--line); background: var(--panel); overflow: auto; }
.ring { align-self: center; max-width: 200px; flex: none; }
.count { font-size: 2rem; letter-spacing: -0.02em; }
.stages { display: grid; gap: var(--s2); }
.stages li { color: var(--soft); padding-left: var(--s5); position: relative; }
.stages li::before { content: ''; position: absolute; left: 2px; top: 0.5em; width: 9px; height: 9px; border-radius: 50%; border: 2px solid var(--line); }
.stages .done::before { background: var(--mat); border-color: var(--mat); }
.stages .now { color: var(--ink); font-weight: 650; }
.doing { display: block; font-weight: 400; }
.stages .now::before { border-color: var(--mark); background: var(--mark); }
@media (prefers-reduced-motion: no-preference) {
  .stages .now::before { animation: beat 1.4s ease-in-out infinite alternate; }
  @keyframes beat { to { opacity: 0.35; } }
}
@media (max-width: 899px) {
  .panes { grid-template-columns: minmax(0, 1fr); grid-template-rows: minmax(160px, 1fr) auto; }
  .side { border-left: 0; border-top: 1px solid var(--line); gap: var(--s4); padding: var(--s4); }
  .ring { max-width: 132px; }
}
</style>
