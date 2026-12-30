<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from 'vue'
import PhotoCredit from './PhotoCredit.vue'
import { getExample } from '../examples.js'
import SpanSlider from './SpanSlider.vue'
import Icon from './Icon.vue'
import { NO_VIEW, matCell, openView } from './sceneView.js'
import { app, bounds, cropModel, current, edits, openBuild, resetEdits, result, sizeModel, turnModel } from '../store/app.js'
import { getQuality } from '../engine/quality.js'
import { finished } from '../geometry/model.js'
import { exportModel, FORMATS } from '../export/index.js'
import { download } from '../export/download.js'

const host = ref(null)
const view = shallowRef(null)
const blind = ref(false)
const tool = ref(null) // size · crop · turn
const color = ref(true)
const points = ref([])
const typed = ref('')
const draft = ref(null) // crop being set
const busy = ref('')
const exportNote = ref('')

const model = computed(() => current.value.model)
const stats = computed(() => current.value.stats)
const noOutline = computed(() => {
  const why = stats.value.cutoutWhy ?? ''
  if (/^no-word/.test(why)) return 'Nothing in the photos matched that word, so this model was made without an outline. Crop it, or go back and point at the object.'
  if (/^no-model/.test(why)) return 'The outline tools didn’t load, so this model was made without an outline. Check your connection before you build again.'
  return 'The outline didn’t fit the object, so this model was made without it. Crop it, or go back and point at the object.'
})
const level = computed(() => getQuality(model.value.quality))
const sized = computed(() => edits.version >= 0 && !!model.value.edits.mmPerUnit)
const size = computed(() => result.value?.check?.size ?? [0, 0, 0])
const fmt = (v) => (v >= 100 ? v.toFixed(0) : v.toFixed(1))
const placedShare = computed(() => stats.value.placed / stats.value.photos)

// While cropping, the whole model is shown and the box cuts it on screen only.
const shown = computed(() => {
  if (edits.version < 0) return null
  if (tool.value !== 'crop') return result.value
  const m = model.value
  return finished({ ...m, edits: { ...m.edits, crop: null } }, { withTexture: true })
})
let first = true
function show() {
  if (!view.value || !shown.value?.solid) return
  view.value.setModel(shown.value, current.value.pages, { color: color.value })
  const { min, max, size: s } = shown.value.check
  const extent = Math.max(...s)
  view.value.setMat(extent * 1.6, matCell(extent * 1.6))
  view.value.frame({ min, max }, { keep: !first })
  first = false
  points.value = []
  paintCrop()
}
const boxOnScreen = (crop) => {
  const { center, scale } = shown.value.move
  return { min: crop.min.map((v, a) => (v - center[a]) * scale), max: crop.max.map((v, a) => (v - center[a]) * scale) }
}
const paintCrop = () => view.value?.setCrop(tool.value === 'crop' && draft.value ? boxOnScreen(draft.value) : null)

onMounted(() => {
  view.value = openView(host.value)
  blind.value = !view.value
  show()
})
onBeforeUnmount(() => view.value?.dispose())
watch([shown, color], show)
watch(() => app.buildId, () => (first = true))

function choose(id) {
  if (tool.value === 'crop' && draft.value) applyCrop()
  tool.value = tool.value === id ? null : id
  points.value = []
  view.value?.setMarks([])
  if (tool.value === 'crop') {
    const b = bounds.value
    const c = model.value.edits.crop
    draft.value = c ? { min: [...c.min], max: [...c.max] } : { min: [...b.min], max: [...b.max] }
    nextTick(paintCrop)
  } else draft.value = null
}
const setSpan = (axis, { low, high }) => {
  draft.value = { min: draft.value.min.map((v, a) => (a === axis ? low : v)), max: draft.value.max.map((v, a) => (a === axis ? high : v)) }
  paintCrop()
}
function applyCrop() {
  const b = bounds.value
  const same = [0, 1, 2].every((a) => Math.abs(draft.value.min[a] - b.min[a]) < b.size[a] * 1e-3 && Math.abs(draft.value.max[a] - b.max[a]) < b.size[a] * 1e-3)
  cropModel(same ? null : draft.value)
}

// Measuring: a click that didn't drag the view.
let down = null
const press = (e) => (down = [e.clientX, e.clientY])
function release(e) {
  if (tool.value !== 'size' || !down || Math.hypot(e.clientX - down[0], e.clientY - down[1]) > 5) return
  const p = view.value?.pick(e)
  if (!p) return
  points.value = points.value.length === 2 ? [p] : [...points.value, p]
  view.value.setMarks(points.value)
  if (points.value.length === 2) nextTick(() => document.getElementById('length')?.focus())
}
const measured = computed(() => (points.value.length === 2 ? Math.hypot(...points.value[0].map((v, a) => v - points.value[1][a])) : 0))
const typedMm = computed(() => Number(String(typed.value).replace(',', '.')))
function useMeasure() {
  if (!(typedMm.value > 0) || !measured.value) return
  // Distances on screen already include the current size.
  sizeModel(measured.value / (model.value.edits.mmPerUnit ?? 1), typedMm.value)
  typed.value = ''
}
function useSide(axis, e) {
  const mm = Number(e.target.value.replace(',', '.'))
  if (mm > 0) sizeModel(size.value[axis] / (model.value.edits.mmPerUnit ?? 1), mm)
}

const sides = [
  { axis: 0, label: 'Width' },
  { axis: 1, label: 'Depth' },
  { axis: 2, label: 'Height' },
]
async function save(format) {
  busy.value = format.id
  exportNote.value = ''
  try {
    const file = await exportModel(current.value, format.id, app.scan.name)
    download(file)
    exportNote.value = `${file.name} saved${file.units === 'mm' ? ' in millimeters' : ''}.`
  } catch (err) {
    exportNote.value = `The file couldn’t be made. ${err.message}`
  } finally {
    busy.value = ''
  }
}
const keys = (e) => {
  const move = { ArrowLeft: [-0.12, 0], ArrowRight: [0.12, 0], ArrowUp: [0, -0.1], ArrowDown: [0, 0.1] }[e.key]
  if (!move) return
  e.preventDefault()
  view.value?.nudge(...move)
}
const again = () => (app.screen = 'setup')
const reset = reactive({ sure: false })
const example = computed(() => getExample(app.scan?.example))
</script>

<template>
  <div class="panes">
    <div class="stage">
      <div ref="host" class="canvas" :class="{ aim: tool === 'size' }" tabindex="0" role="img" aria-label="3D model. Drag, or use the arrow keys, to turn it." @pointerdown="press" @pointerup="release" @keydown="keys" />
      <div class="over">
        <button v-if="!blind" class="button small" :aria-pressed="!color" @click="color = !color"><Icon :name="color ? 'cube' : 'color'" />{{ color ? 'Show shape only' : 'Show color' }}</button>
      </div>
      <p v-if="result && !result.solid" class="note empty">The crop leaves nothing. Widen it, or start over.</p>
      <p v-else-if="blind" class="note empty">{{ NO_VIEW }}</p>
      <p v-else class="legend small num" :class="{ soft: !sized }">
        <template v-if="sized">{{ fmt(size[0]) }} × {{ fmt(size[1]) }} × {{ fmt(size[2]) }} mm. Small squares are {{ matCell(Math.max(...size) * 1.6) }} mm.</template>
        <template v-else>No real size yet</template>
      </p>
    </div>

    <aside class="side stack loose">
      <p v-if="placedShare < 0.9" class="note small"><strong>{{ stats.placed }} of {{ stats.photos }} photos fit together.</strong> Holes or odd shapes are likely. More overlap between photos fixes this.</p>
      <p v-if="stats.isolated === false && app.scan.options.removeTable" class="note small"><strong>The table is still here.</strong> It couldn’t be told apart from the object, so crop it by hand.</p>

      <section>
        <h2>Prepare</h2>
        <div class="tool">
          <button class="toggle" :aria-expanded="tool === 'size'" @click="choose('size')"><span>Size</span><span class="small num" :class="sized ? '' : 'need'">{{ sized ? `${fmt(Math.max(...size))} mm longest side` : 'Not set' }}</span></button>
          <div v-if="tool === 'size'" class="panel stack">
            <div class="stack tight">
              <h3>Measure one part of the real object</h3>
              <p class="small soft">{{ points.length === 0 ? 'Click two points on the model that you can also reach with a ruler or calipers.' : points.length === 1 ? 'Now click the second point.' : 'Type the real distance between them.' }}</p>
              <form v-if="points.length === 2" class="row line" @submit.prevent="useMeasure">
                <label class="grow"><span class="sr">Real distance in millimeters</span><input id="length" v-model="typed" class="field num" inputmode="decimal" placeholder="Distance in mm" autocomplete="off" /></label>
                <button class="button main" :disabled="!(typedMm > 0)">Set size</button>
              </form>
            </div>
            <div class="stack tight">
              <h3>Or type one side, in mm</h3>
              <div class="sides">
                <label v-for="s in sides" :key="s.axis"><span class="small">{{ s.label }}</span><input class="field num" inputmode="decimal" :value="sized ? fmt(size[s.axis]) : ''" @change="useSide(s.axis, $event)" /></label>
              </div>
            </div>
          </div>
        </div>
        <div class="tool">
          <button class="toggle" :aria-expanded="tool === 'crop'" @click="choose('crop')"><span>Crop</span><span class="small soft">{{ model.edits.crop && edits.version >= 0 ? 'On' : 'Whole model' }}</span></button>
          <div v-if="tool === 'crop' && draft" class="panel stack tight">
            <SpanSlider label="Width" :ends="['left', 'right']" :min="bounds.min[0]" :max="bounds.max[0]" :low="draft.min[0]" :high="draft.max[0]" @change="setSpan(0, $event)" />
            <SpanSlider label="Depth" :ends="['front', 'back']" :min="bounds.min[1]" :max="bounds.max[1]" :low="draft.min[1]" :high="draft.max[1]" @change="setSpan(1, $event)" />
            <SpanSlider label="Height" :ends="['bottom', 'top']" :min="bounds.min[2]" :max="bounds.max[2]" :low="draft.min[2]" :high="draft.max[2]" @change="setSpan(2, $event)" />
            <div class="row"><button class="button main" @click="choose('crop')">Apply crop</button><button class="button quiet" @click="draft = { min: [...bounds.min], max: [...bounds.max] }; paintCrop()">Whole model</button></div>
            <p class="small soft">Each cut is closed flat, so the model stays printable.</p>
          </div>
        </div>
        <div class="tool">
          <button class="toggle" :aria-expanded="tool === 'turn'" @click="choose('turn')"><span>Turn</span><span class="small soft">Stand it another way</span></button>
          <div v-if="tool === 'turn'" class="panel row">
            <button class="button" @click="turnModel('x')">Tip forward</button>
            <button class="button" @click="turnModel('y')">Tip sideways</button>
            <button class="button" @click="turnModel('z')">Spin</button>
          </div>
        </div>
        <button v-if="!reset.sure" class="button quiet small undo" @click="reset.sure = true">Undo all changes</button>
        <div v-else class="row"><button class="button" @click="resetEdits(); reset.sure = false; tool = null">Undo size, crop and turns</button><button class="button quiet" @click="reset.sure = false">Keep them</button></div>
      </section>

      <section class="stack tight">
        <h2>Export</h2>
        <p v-if="!sized" class="small need">Set a size first, or the print will come out the wrong size.</p>
        <p v-else-if="result?.check?.closed" class="small soft">Closed solid, ready to slice.</p>
        <p v-else-if="result?.check" class="small need">The surface has {{ result.check.openEdges }} open edges. Your slicer may need to repair it.</p>
        <div class="formats">
          <button v-for="f in FORMATS" :key="f.id" class="button" :class="{ main: f.id === '3mf' }" :disabled="!!busy || !result?.solid" @click="save(f)">
            <span>{{ busy === f.id ? 'Saving' : f.label }}</span><small>{{ f.use }}</small>
          </button>
        </div>
        <p v-if="exportNote" class="small" role="status">{{ exportNote }}</p>
      </section>

      <section class="stack tight">
        <h2>{{ level.label }} model</h2>
        <dl class="small num facts">
          <div v-if="stats.lidar === 'only'"><dt>Depth pictures</dt><dd>{{ stats.photos }}</dd></div>
          <div v-else><dt>Photos placed</dt><dd>{{ stats.placed }} of {{ stats.photos }}</dd></div>
          <div v-if="stats.lidar"><dt>Size</dt><dd>{{ model.edits.byHand && edits.version >= 0 ? 'Set by you' : stats.lidar === 'no match' ? 'LiDAR didn’t match' : 'From LiDAR' }}</dd></div>
          <div v-if="stats.lidarFilled"><dt>Filled in by LiDAR</dt><dd>{{ stats.lidarFilled.toLocaleString() }} points</dd></div>
          <div v-if="stats.cutout"><dt>Outlined in</dt><dd>{{ stats.cutout }} photos</dd></div>
          <div v-if="stats.filled"><dt>Filled where no photo saw</dt><dd>{{ stats.filled.toLocaleString() }} points</dd></div>
          <div><dt>Triangles</dt><dd>{{ stats.triangles.toLocaleString() }}</dd></div>
          <div><dt>Time</dt><dd>{{ stats.seconds >= 60 ? `${Math.floor(stats.seconds / 60)} min ${stats.seconds % 60} s` : `${stats.seconds} s` }}</dd></div>
        </dl>
        <p v-if="/storage/.test(stats.eased)" class="small note">This browser had too little storage room for {{ level.label }}, so the depth pictures were made smaller. Make room under Storage on the first screen, or leave the private window, and build again.</p>
        <p v-else-if="stats.eased" class="small note">Built with less detail than {{ level.label }} can have, to fit in memory. Close other tabs, or raise Memory to use under Advanced.</p>
        <p v-if="stats.cutout === 0" class="small note">{{ noOutline }}</p>
        <PhotoCredit v-if="example" :example="example">{{ example.size }} Keep this credit if you share the model.</PhotoCredit>
        <button class="button" @click="again">Build at another quality</button>
        <label v-if="app.scan.builds.length > 1" class="stack tight"><span class="small">Models of this scan</span>
          <select class="field" :value="app.buildId" @change="openBuild($event.target.value)">
            <option v-for="b in app.scan.builds" :key="b.id" :value="b.id">{{ getQuality(b.quality).label }}, {{ new Date(b.createdAt).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }) }}</option>
          </select>
        </label>
      </section>
    </aside>
  </div>
</template>

<style scoped>
.panes { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) 360px; }
.stage { position: relative; min-height: 0; background: var(--stage); overflow: hidden; }
.canvas { position: absolute; inset: 0; }
.canvas:focus-visible { outline-offset: -3px; }
.canvas :deep(canvas) { display: block; touch-action: none; cursor: grab; }
.canvas.aim :deep(canvas) { cursor: crosshair; }
.over { position: absolute; top: var(--s4); right: var(--s4); }
.legend { position: absolute; left: var(--s4); bottom: var(--s4); padding: var(--s1) var(--s2); border-radius: var(--r1); background: color-mix(in srgb, var(--panel) 85%, transparent); }
.empty { position: absolute; left: var(--s4); right: var(--s4); bottom: var(--s4); max-width: 34rem; }
.side { padding: var(--s5); border-left: 1px solid var(--line); background: var(--panel); overflow: auto; }
.tool { border-bottom: 1px solid var(--line); }
.toggle { all: unset; box-sizing: border-box; width: 100%; min-height: 48px; display: flex; align-items: center; justify-content: space-between; gap: var(--s3); cursor: pointer; font-weight: 600; }
.toggle:focus-visible { outline: 3px solid var(--mat); outline-offset: 2px; }
.toggle:hover > :first-child { text-decoration: underline; text-underline-offset: 3px; }
.toggle .small { font-weight: 400; }
.need { color: var(--mark); font-weight: 600 !important; }
.panel { padding: var(--s1) 0 var(--s5); }
.line { flex-wrap: nowrap; }
.grow { flex: 1; min-width: 0; }
.sides { display: grid; grid-template-columns: repeat(3, 1fr); gap: var(--s2); }
.undo { margin: var(--s1) 0 0 calc(-1 * var(--s3)); font-weight: 500; }
.formats { display: grid; grid-template-columns: 1fr 1fr; gap: var(--s2); }
.formats .button { flex-direction: column; gap: 0; padding-block: var(--s2); min-height: 56px; line-height: 1.25; }
.formats .main { grid-column: 1 / -1; }
.formats small { font-weight: 400; font-size: 0.8125rem; opacity: 0.85; }
.facts { display: grid; gap: var(--s1); margin: 0; }
.facts div { display: flex; justify-content: space-between; }
.facts dt { color: var(--soft); }
.facts dd { margin: 0; }
@media (max-width: 899px) {
  .panes { flex: none; grid-template-columns: minmax(0, 1fr); }
  .stage { height: 56dvh; position: sticky; top: 0; z-index: 1; }
  .side { border-left: 0; padding: var(--s4); overflow: visible; }
}
</style>
