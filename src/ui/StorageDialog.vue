<script setup>
// What the app keeps on this device, and a way to clear each part or all of it.
import { computed, nextTick, onMounted, ref } from 'vue'
import { app, clearData, measureRoom, removeScan } from '../store/app.js'
import { roomText } from '../store/room.js'

const emit = defineEmits(['close'])
const dialog = ref(null)
const asking = ref(null)
const busy = ref(false)
const said = ref('')
onMounted(() => {
  dialog.value.showModal()
  measureRoom().catch(() => {})
})

const bytes = (s) => app.room?.scans.get(s.id) ?? 0
const count = computed(() => `${app.scans.length} ${app.scans.length === 1 ? 'scan' : 'scans'}`)
const others = computed(() =>
  [
    { id: 'tools', name: 'Outline tools', about: 'They load again when you cut out an object.', bytes: app.room?.tools },
    { id: 'leftovers', name: 'Files from stopped builds', about: 'Nothing needs them.', bytes: app.room?.leftovers },
  ].filter((r) => r.bytes > 0),
)
const question = computed(() => {
  if (asking.value === 'scans') return `This deletes ${count.value}, with the photos and models in ${app.scans.length === 1 ? 'it' : 'them'}. Files you exported stay. It can’t be undone.`
  return `This deletes ${app.scans.length ? `${count.value} with photos and models, and ` : ''}everything else the app keeps here. Files you exported stay. It can’t be undone.`
})

async function ask(what) {
  asking.value = what
  await nextTick()
  dialog.value.querySelector('.keep')?.focus()
}
async function clear(act, done) {
  busy.value = true
  const before = app.room?.total ?? 0
  try {
    await act()
    await measureRoom()
    said.value = `${done} ${roomText(Math.max(0, before - app.room.total))} freed.`
  } catch (err) {
    said.value = `That didn’t work. ${err.message}`
  } finally {
    asking.value = null
    busy.value = false
    await nextTick()
    dialog.value?.querySelector('h2').focus()
  }
}
</script>

<template>
  <dialog ref="dialog" aria-labelledby="storage-title" @close="emit('close')">
    <div class="stack">
      <div>
        <h2 id="storage-title" tabindex="-1">Storage on this device</h2>
        <p class="small soft">Roundabout keeps {{ roomText(app.room?.total ?? 0) }} in this browser. High quality needs about 1.5 GB free while it builds.</p>
      </div>
      <ul v-if="app.scans.length || others.length" class="list">
        <li v-for="s in app.scans" :key="s.id">
          <div><strong>{{ s.name }}</strong><span class="small soft">{{ roomText(bytes(s)) }}, {{ s.builds.length ? `${s.builds.length} ${s.builds.length === 1 ? 'model' : 'models'}` : 'not built yet' }}</span></div>
          <div v-if="asking === s.id" class="row">
            <button class="button danger" :disabled="busy" @click="clear(() => removeScan(s.id), `${s.name} is deleted.`)">Delete for good</button>
            <button class="button quiet keep" :disabled="busy" @click="asking = null">Keep</button>
          </div>
          <button v-else class="button" :disabled="busy" :aria-label="`Delete ${s.name}`" @click="ask(s.id)">Delete</button>
        </li>
        <li v-for="r in others" :key="r.id">
          <div><strong>{{ r.name }}</strong><span class="small soft">{{ roomText(r.bytes) }}. {{ r.about }}</span></div>
          <button class="button" :disabled="busy" :aria-label="`Clear ${r.name}`" @click="clear(() => clearData(r.id), `${r.name} cleared.`)">Clear</button>
        </li>
      </ul>
      <p role="status" class="small line">{{ busy ? 'Clearing…' : said }}</p>
      <div v-if="asking === 'scans' || asking === 'everything'" class="note bad stack">
        <p>{{ question }}</p>
        <div class="row">
          <button class="button danger" :disabled="busy" @click="clear(() => clearData(asking), asking === 'scans' ? 'All scans are deleted.' : 'Everything is cleared.')">{{ asking === 'scans' ? 'Delete all scans' : 'Clear everything' }}</button>
          <button class="button quiet keep" :disabled="busy" @click="asking = null">Keep</button>
        </div>
      </div>
      <div v-else class="row spread">
        <div class="row">
          <button v-if="app.scans.length > 1 && others.length" class="button" :disabled="busy" @click="ask('scans')">Delete all scans</button>
          <button v-if="app.room?.total" class="button" :disabled="busy" @click="ask('everything')">Clear everything</button>
        </div>
        <button class="button main" @click="dialog.close()">Done</button>
      </div>
    </div>
  </dialog>
</template>

<style scoped>
dialog { border: 1px solid var(--line); border-radius: var(--r2); background: var(--panel); color: var(--ink); padding: var(--s5); width: min(560px, calc(100vw - 24px)); max-height: calc(100dvh - 24px); overflow: auto; }
dialog::backdrop { background: rgb(0 0 0 / 0.55); }
h2:focus { outline: none; }
.list { display: grid; }
.list li { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: var(--s2) var(--s4); padding: var(--s3) 0; border-top: 1px solid var(--line); }
.list li > div:first-child { display: grid; min-width: 0; flex: 1 1 12rem; }
.list strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.line:empty { display: none; }
.danger { color: var(--stop); border-color: var(--stop); }
</style>
