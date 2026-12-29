<script setup>
// Point at the object in one photo and see its outline at once. A second click adds a part
// that was missed; "Not this" takes a part away.
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { outline, shareOf } from '../segment/segment.js'
import { photoFile, plan, thumbUrl } from '../store/app.js'

const props = defineProps({ start: Object })
const emit = defineEmits(['done', 'close'])
const dialog = ref(null)
const layer = ref(null)
const usable = computed(() => plan.value.filter((p) => p.use))
const key = ref(props.start?.photo && usable.value.some((p) => p.key === props.start.photo) ? props.start.photo : usable.value[Math.floor(usable.value.length / 2)]?.key)
const marks = reactive({ points: [], not: [] })
const adding = ref(true)
const url = ref('')
const state = ref('')
const problem = ref('')
const found = ref(false)
let file = null
let turn = 0

onMounted(() => {
  dialog.value.showModal()
  const strip = dialog.value.querySelector('.strip')
  const mine = strip.querySelector('[aria-pressed="true"]')
  if (mine) strip.scrollLeft = mine.offsetLeft - strip.offsetLeft - strip.clientWidth / 2
})
watch(
  key,
  async (k) => {
    Object.assign(marks, k === props.start?.photo ? { points: [...props.start.points], not: [...(props.start.not ?? [])] } : { points: [], not: [] })
    clear()
    const mine = ++turn
    url.value = ''
    problem.value = ''
    try {
      file = await photoFile(k)
      if (mine !== turn) return
      url.value = URL.createObjectURL(file)
      if (marks.points.length) await draw()
    } catch {
      problem.value = 'That photo couldn’t be opened. Choose another one.'
    }
  },
  { immediate: true },
)
watch(url, (_, old) => old && URL.revokeObjectURL(old))

function clear() {
  found.value = false
  layer.value?.getContext('2d').clearRect(0, 0, layer.value.width, layer.value.height)
}
async function draw() {
  const mine = ++turn
  if (!marks.points.length) return clear()
  state.value = 'Finding the outline…'
  problem.value = ''
  try {
    const m = await outline({ key: key.value, file, points: marks.points.map((p) => [...p]), not: marks.not.map((p) => [...p]), whole: marks.points.length === 1 && !marks.not.length })
    if (mine !== turn) return
    const canvas = layer.value
    canvas.width = m.w
    canvas.height = m.h
    const pen = canvas.getContext('2d')
    const px = pen.createImageData(m.w, m.h)
    // The rest goes dark and the object keeps its colors, with a bright edge around it.
    for (let y = 0; y < m.h; y++)
      for (let x = 0; x < m.w; x++) {
        const i = y * m.w + x
        const edge = m.data[i] && (!x || !y || !m.data[i - 1] || !m.data[i + 1] || !m.data[i - m.w] || !m.data[i + m.w])
        px.data.set(edge ? [55, 225, 175, 255] : m.data[i] ? [0, 0, 0, 0] : [10, 16, 15, 170], i * 4)
      }
    pen.putImageData(px, 0, 0)
    found.value = shareOf(m) > 0.001
    if (!found.value) problem.value = 'Nothing was found there. Try another spot.'
  } catch {
    if (mine === turn) problem.value = 'The outline step didn’t load. Check your connection and try again.'
  } finally {
    if (mine === turn) state.value = ''
  }
}
function mark(e) {
  const box = e.currentTarget.getBoundingClientRect()
  // A press of Enter on the photo has no place of its own: the middle is the best guess.
  const spot = e.detail === 0 ? [0.5, 0.5] : [(e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height]
  ;(adding.value || !marks.points.length ? marks.points : marks.not).push(spot)
  draw()
}
function again() {
  marks.points = []
  marks.not = []
  adding.value = true
  problem.value = ''
  turn++
  state.value = ''
  clear()
}
const at = ([u, v]) => ({ left: `${u * 100}%`, top: `${v * 100}%` })
</script>

<template>
  <dialog ref="dialog" aria-labelledby="point-title" @close="emit('close')">
    <div class="stack">
      <div>
        <h2 id="point-title">Point at the object</h2>
        <p class="small soft">Click the middle of it. The rest of the photo goes dark.</p>
      </div>
      <button type="button" class="stage" :disabled="!url" aria-label="Photo. Click the object" @click="mark">
        <img v-if="url" :src="url" alt="" draggable="false" />
        <canvas ref="layer" aria-hidden="true"></canvas>
        <i v-for="(p, i) in marks.points" :key="`p${i}`" :style="at(p)">+</i>
        <i v-for="(p, i) in marks.not" :key="`n${i}`" class="no" :style="at(p)">−</i>
      </button>
      <p role="status" class="small line">{{ state || problem || (found ? 'Is anything missing? Click it to add it.' : 'Choose a photo that shows all of the object.') }}</p>
      <div class="row">
        <button type="button" class="button" :aria-pressed="adding" @click="adding = true">Object</button>
        <button type="button" class="button" :aria-pressed="!adding" :disabled="!marks.points.length" @click="adding = false">Not this</button>
        <button type="button" class="button quiet" :disabled="!marks.points.length" @click="again">Start over</button>
      </div>
      <ul class="strip" aria-label="Photos">
        <li v-for="(p, i) in usable" :key="p.key">
          <button type="button" :aria-pressed="p.key === key" :aria-label="`Photo ${i + 1}`" @click="key = p.key"><img :src="thumbUrl(p)" alt="" loading="lazy" /></button>
        </li>
      </ul>
      <div class="row end">
        <button type="button" class="button" @click="dialog.close()">Cancel</button>
        <button type="button" class="button main" :disabled="!found || !!state" @click="emit('done', { photo: key, points: marks.points.map((p) => [...p]), not: marks.not.map((p) => [...p]) })">Use this outline</button>
      </div>
    </div>
  </dialog>
</template>

<style scoped>
dialog { border: 1px solid var(--line); border-radius: var(--r2); background: var(--panel); color: var(--ink); padding: var(--s5); width: min(720px, calc(100vw - 24px)); max-height: calc(100dvh - 24px); overflow: auto; }
dialog::backdrop { background: rgb(0 0 0 / 0.55); }
.stage { all: unset; position: relative; display: block; justify-self: center; align-self: center; cursor: crosshair; background: var(--well); border-radius: var(--r1); overflow: hidden; min-height: 160px; min-width: 120px; touch-action: manipulation; }
.stage:focus-visible { outline: 3px solid var(--mat); outline-offset: 2px; }
.stage img { max-height: min(52dvh, 480px); max-width: 100%; width: auto; }
canvas { position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none; }
i { position: absolute; width: 22px; height: 22px; margin: -11px; border-radius: 50%; background: var(--mat); color: var(--mat-ink); border: 2px solid #fff; font: 700 14px/18px system-ui; text-align: center; pointer-events: none; }
i.no { background: var(--stop); }
.line { min-height: 1.5em; }
.strip { display: flex; gap: var(--s2); overflow-x: auto; padding: 4px; margin: 0 -4px; }
.strip li { flex: none; }
.strip button { all: unset; cursor: pointer; display: block; border-radius: var(--r1); overflow: hidden; border: 3px solid transparent; }
.strip button[aria-pressed='true'] { border-color: var(--mat); }
.strip button:focus-visible { outline: 3px solid var(--mat); }
.strip img { width: 72px; max-width: none; height: 54px; object-fit: cover; }
.end { justify-content: end; }
</style>
