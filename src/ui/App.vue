<script setup>
import { computed, defineAsyncComponent, onMounted, ref } from 'vue'
import { APP } from '../config.js'
import { app, goHome, loadScans, renameScan } from '../store/app.js'
import AddScreen from './AddScreen.vue'
import SetupScreen from './SetupScreen.vue'
import Icon from './Icon.vue'
import LogPanel from './LogPanel.vue'
import SettingsDialog from './SettingsDialog.vue'
import StorageDialog from './StorageDialog.vue'
import { isDark, look } from '../store/look.js'
import logo from '../../public/icon.svg?url'
const BuildingScreen = defineAsyncComponent(() => import('./BuildingScreen.vue'))
const LiveScreen = defineAsyncComponent(() => import('./LiveScreen.vue'))
const ResultScreen = defineAsyncComponent(() => import('./ResultScreen.vue'))

const screen = computed(() => ({ add: AddScreen, setup: SetupScreen, building: BuildingScreen, result: ResultScreen, live: LiveScreen })[app.screen])
const steps = [
  { id: 'add', label: 'Add' },
  { id: 'setup', label: 'Set up' },
  { id: 'building', label: 'Build' },
  { id: 'result', label: 'Model' },
]
const at = computed(() => steps.findIndex((s) => s.id === app.screen))
const name = ref('')
const editing = ref(false)
const startNaming = () => {
  name.value = app.scan.name
  editing.value = true
}
const endNaming = () => {
  if (editing.value) renameScan(name.value)
  editing.value = false
}
const setting = ref(false)
const storing = ref(false)
const vFocus = { mounted: (el) => el.select() }
onMounted(loadScans)
</script>

<template>
  <div class="shell" :class="app.screen">
    <header class="bar">
      <button class="button quiet brand" :disabled="app.screen === 'building'" :title="app.screen === 'add' ? null : 'Back to all scans'" @click="app.screen !== 'add' && goHome()"><img :src="logo" alt="" width="28" height="28" />{{ APP.name }}</button>
      <template v-if="app.scan">
        <input v-if="editing" v-model="name" v-focus class="field title" aria-label="Scan name" @blur="endNaming" @keydown.enter="endNaming" @keydown.esc="editing = false" />
        <button v-else class="button quiet title" title="Rename" :disabled="app.screen === 'building'" @click="startNaming">{{ app.scan.name }}</button>
      </template>
      <div class="end">
        <ol v-if="app.scan" class="steps small" aria-label="Progress">
          <li v-for="(s, i) in steps" :key="s.id" :class="{ now: i === at, done: i < at }" :aria-current="i === at ? 'step' : null">{{ s.label }}</li>
        </ol>
        <button v-if="look.log" class="button quiet only on" aria-label="Hide the log" title="Hide the log" @click="look.log = false"><Icon name="log" /></button>
        <button class="button quiet only" :aria-label="isDark() ? 'Use light colors' : 'Use dark colors'" :title="isDark() ? 'Use light colors' : 'Use dark colors'" @click="look.theme = isDark() ? 'light' : 'dark'"><Icon :name="isDark() ? 'sun' : 'moon'" /></button>
        <button class="button quiet only storage" aria-label="Storage" title="Storage" :disabled="app.screen === 'building'" @click="storing = true"><Icon name="storage" /></button>
        <button class="button quiet only" aria-label="Settings" title="Settings" @click="setting = true"><Icon name="cog" /></button>
      </div>
    </header>
    <main>
      <div v-if="app.problem" class="note bad problem row spread" role="alert">
        <div>
          <h2>{{ app.problem.title }}</h2>
          <p>{{ app.problem.body }}</p>
          <p v-if="app.problem.detail" class="small soft">Reason given: {{ app.problem.detail }}</p>
        </div>
        <button class="button quiet" @click="app.problem = null">Dismiss</button>
      </div>
      <p v-if="app.saveFailed" class="note problem" role="status">This model isn’t saved, because this browser is out of storage. Export it before you close the page.</p>
      <component :is="screen" />
    </main>
    <LogPanel v-if="look.log" />
    <SettingsDialog v-if="setting" @close="setting = false" />
    <StorageDialog v-if="storing" @close="storing = false" />
  </div>
</template>

<style scoped>
.shell { min-height: 100%; display: grid; grid-template-rows: auto 1fr auto; }
.shell.live, .shell.setup, .shell.building, .shell.result { height: 100dvh; }
.bar {
  display: grid;
  grid-template-columns: 1fr auto 1fr;
  align-items: center;
  gap: var(--s3);
  padding: var(--s2) max(var(--s4), env(safe-area-inset-right)) var(--s2) max(var(--s4), env(safe-area-inset-left));
  min-height: 60px;
  border-bottom: 1px solid var(--line);
  background: var(--panel);
}
.bar > :first-child { justify-self: start; }
.brand { font-size: 1.0625rem; font-weight: 650; letter-spacing: -0.01em; gap: 10px; padding: 0 var(--s3) 0 var(--s2); }
.end { grid-column: 3; display: flex; align-items: center; justify-self: end; gap: 2px; }
.end .on { color: var(--mat); background: var(--mat-wash); border-color: var(--mat); }
.title { max-width: min(46vw, 28rem); overflow: hidden; text-overflow: ellipsis; display: block; line-height: var(--target); }
.bar > .button:first-child { margin-left: calc(-1 * var(--s2)); }
.steps { display: flex; gap: var(--s4); margin-right: var(--s4); color: var(--soft); }
.steps li { padding-block: var(--s1); border-bottom: 2px solid transparent; }
.steps .now { color: var(--ink); font-weight: 650; border-color: var(--mat); }
main { min-height: 0; display: flex; flex-direction: column; }
.problem { margin: var(--s4); flex-wrap: nowrap; }
@media (max-width: 719px) {
  .bar { grid-template-columns: auto minmax(0, 1fr) auto; gap: var(--s1); }
  .steps, .storage { display: none; }
  .setup .brand, .building .brand, .result .brand { font-size: 0; gap: 0; }
  .title { justify-self: start; max-width: 100%; }
}
@media (min-width: 720px) and (max-width: 1099px) { .steps { display: none; } }
@media (max-width: 899px) {
  .log { position: sticky; bottom: 0; z-index: 2; }
  .shell.live, .shell.setup, .shell.result { height: auto; }
  .setup main, .result main { min-height: auto; }
}
</style>
