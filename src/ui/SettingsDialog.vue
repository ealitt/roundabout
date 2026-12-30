<script setup>
// Colors, the side of the toolbar, and the log. Kept on this device.
import { onMounted, ref } from 'vue'
import { look } from '../store/look.js'
import Icon from './Icon.vue'

const emit = defineEmits(['close'])
const dialog = ref(null)
onMounted(() => dialog.value.showModal())
const COLORS = [
  { id: 'system', label: 'As the device', icon: 'auto' },
  { id: 'light', label: 'Light', icon: 'sun' },
  { id: 'dark', label: 'Dark', icon: 'moon' },
]
const SIDES = [
  { id: 'left', label: 'On the left', icon: 'left' },
  { id: 'right', label: 'On the right', icon: 'right' },
]
</script>

<template>
  <dialog ref="dialog" aria-labelledby="settings-title" @close="emit('close')">
    <div class="stack loose">
      <div class="row spread">
        <h2 id="settings-title">Settings</h2>
        <button class="button quiet only" aria-label="Close settings" @click="dialog.close()"><Icon name="close" /></button>
      </div>
      <fieldset>
        <legend>Colors</legend>
        <div class="pick">
          <label v-for="c in COLORS" :key="c.id"><input v-model="look.theme" type="radio" name="theme" :value="c.id" class="sr" /><span><Icon :name="c.icon" :size="18" />{{ c.label }}</span></label>
        </div>
      </fieldset>
      <fieldset class="wide">
        <legend>Toolbar</legend>
        <div class="pick">
          <label v-for="c in SIDES" :key="c.id"><input v-model="look.side" type="radio" name="side" :value="c.id" class="sr" /><span><Icon :name="c.icon" :size="18" />{{ c.label }}</span></label>
        </div>
      </fieldset>
      <label class="switch">
        <span>Show the log<small class="soft">Every step the app takes, line by line, along the bottom. For finding out why something goes wrong.</small></span>
        <input v-model="look.log" type="checkbox" role="switch" />
      </label>
      <button class="button main done" @click="dialog.close()">Done</button>
    </div>
  </dialog>
</template>

<style scoped>
dialog { border: 1px solid var(--line); border-radius: var(--r2); background: var(--panel); color: var(--ink); padding: var(--s5); width: min(460px, calc(100vw - 24px)); max-height: calc(100dvh - 24px); overflow: auto; }
dialog::backdrop { background: rgb(0 0 0 / 0.55); }
legend { padding: 0; margin-bottom: var(--s2); font-weight: 600; }
.pick { display: flex; gap: 2px; padding: 3px; border-radius: 9px; background: var(--well); }
.pick label { flex: 1; cursor: pointer; }
.pick span { display: flex; align-items: center; justify-content: center; gap: var(--s1); min-height: 40px; padding: 0 var(--s2); border: 1px solid transparent; border-radius: var(--r1); font-size: 0.9375rem; white-space: nowrap; }
.pick label:hover span { background: var(--hover); }
.pick input:checked + span { background: var(--panel); border-color: var(--mat); color: var(--mat); font-weight: 600; }
.pick input:focus-visible + span { outline: 3px solid var(--mat); outline-offset: 2px; }
.switch { display: flex; align-items: center; justify-content: space-between; gap: var(--s4); cursor: pointer; font-weight: 600; }
.switch small { display: block; font-weight: 400; font-size: 0.875rem; }
.switch input { appearance: none; flex: none; width: 44px; height: 26px; margin: 0; border-radius: 13px; background: var(--soft); position: relative; cursor: pointer; }
.switch input::after { content: ''; position: absolute; top: 3px; left: 3px; width: 20px; height: 20px; border-radius: 50%; background: var(--panel); transition: left 0.15s; }
.switch input:checked { background: var(--mat); }
.switch input:checked::after { left: 21px; }
.done { justify-self: start; align-self: start; }
@media (max-width: 899px) { .wide { display: none; } }
</style>
