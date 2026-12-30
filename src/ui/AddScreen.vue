<script setup>
import { computed, onMounted, ref, watch } from 'vue'
import { live } from '../lidar/live.js'
import { addExample, addFiles, app, measureRoom, openLive, openScan, removeScan, thumbUrl } from '../store/app.js'
import { roomText } from '../store/room.js'
import { EXAMPLES, exampleUrl } from '../examples.js'
import PhotoCredit from './PhotoCredit.vue'
import StorageDialog from './StorageDialog.vue'
import Icon from './Icon.vue'

const over = ref(false)
const photos = ref(null)
const video = ref(null)
const camera = ref(null)
const lidar = ref(null)
const removing = ref(null)
const storing = ref(false)
const anything = computed(() => app.scans.length || app.room?.total > 0)
const sizeOf = (s) => roomText(app.room.scans.get(s.id) ?? 0)
const measured = () => measureRoom().catch(() => {})
onMounted(measured)
watch(() => app.scans.length, measured)
const onPhone = matchMedia('(pointer: coarse)').matches

const pick = (e) => {
  if (e.target.files.length) addFiles(e.target.files)
  e.target.value = ''
}
async function drop(e) {
  over.value = false
  addFiles(await filesFrom(e.dataTransfer))
}
// A dropped folder counts as its photos.
async function filesFrom(data) {
  const entries = [...data.items].map((i) => i.webkitGetAsEntry?.()).filter(Boolean)
  if (!entries.some((e) => e.isDirectory)) return [...data.files]
  const out = []
  const walk = async (entry) => {
    if (entry.isFile) out.push(Object.assign(await new Promise((ok, no) => entry.file(ok, no)), { path: entry.fullPath }))
    else {
      const reader = entry.createReader()
      for (;;) {
        const batch = await new Promise((ok, no) => reader.readEntries(ok, no))
        if (!batch.length) break
        for (const e of batch) await walk(e)
      }
    }
  }
  for (const e of entries) await walk(e)
  return out
}
const when = (t) => new Date(t).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
</script>

<template>
  <div class="page">
    <section class="start">
      <h1>Turn photos of a small object into a 3D model</h1>
      <p class="soft lead">Everything runs on this device. Your photos are not uploaded.</p>

      <div v-if="app.reading" class="drop busy" role="status">
        <h2>{{ app.reading.label }}</h2>
        <progress :value="app.reading.fraction" max="1" :aria-label="app.reading.label" />
      </div>
      <div v-else class="drop" :class="{ over }" @dragover.prevent="over = true" @dragleave="over = false" @drop.prevent="drop">
        <h2>{{ onPhone ? 'Add photos, a video or a LiDAR scan' : 'Drop photos, a video or a LiDAR scan here' }}</h2>
        <div class="row choose">
          <button v-if="live.ready" class="button main" @click="openLive">Scan with LiDAR</button>
          <button class="button" :class="{ main: !live.ready }" @click="photos.click()"><Icon name="photo" />Choose photos</button>
          <button class="button" @click="video.click()"><Icon name="video" />Choose a video</button>
          <button v-if="onPhone" class="button" @click="camera.click()">Record a video</button>
          <button class="button" @click="lidar.click()"><Icon name="cube" />Choose a LiDAR scan</button>
        </div>
        <p class="small soft">30 to 80 photos, or one slow video of about a minute</p>
      </div>
      <input ref="photos" class="sr" type="file" accept="image/*" multiple tabindex="-1" aria-label="Choose photos" @change="pick" />
      <input ref="video" class="sr" type="file" accept="video/*" tabindex="-1" aria-label="Choose a video" @change="pick" />
      <input ref="lidar" class="sr" type="file" accept=".zip,application/zip" tabindex="-1" aria-label="Choose a LiDAR scan" @change="pick" />
      <input ref="camera" class="sr" type="file" accept="video/*" capture="environment" tabindex="-1" aria-label="Record a video" @change="pick" />
    </section>

    <section v-if="anything" class="recent" aria-labelledby="recent">
      <div class="row spread">
        <h2 id="recent">Your scans</h2>
        <button v-if="app.room" class="button" @click="storing = true"><Icon name="storage" />Storage: {{ roomText(app.room.total) }}</button>
      </div>
      <p v-if="!app.scans.length" class="soft">No scans on this device yet.</p>
      <ul class="cards">
        <li v-for="s in app.scans" :key="s.id" class="card">
          <button class="open" @click="openScan(s.id)">
            <img :src="thumbUrl({ key: `${s.id}/cover` })" alt="" />
            <span class="name">{{ s.name }}</span>
            <span class="small soft">{{ s.builds.length ? `Model ready, ${when(s.createdAt)}` : `Not built yet, ${when(s.createdAt)}` }}</span>
            <span v-if="app.room" class="small soft">{{ sizeOf(s) }}</span>
          </button>
          <div v-if="removing === s.id" class="row sure">
            <button class="button" @click="removeScan(s.id)">Delete for good</button>
            <button class="button quiet" @click="removing = null">Keep</button>
          </div>
          <button v-else class="button quiet small" :aria-label="`Delete ${s.name}`" @click="removing = s.id">Delete</button>
        </li>
      </ul>
    </section>

    <section class="recent" aria-labelledby="examples">
      <div>
        <h2 id="examples">Try it with a real scan</h2>
        <p class="small soft">Pick one to load it here, then press Create model.</p>
      </div>
      <ul class="cards wide">
        <li v-for="e in EXAMPLES" :key="e.id" class="card">
          <button class="open" :disabled="!!app.reading" @click="addExample(e.id)">
            <img :src="exampleUrl(e.id, 'cover.jpg')" alt="" loading="lazy" />
            <span class="name">{{ e.name }}</span>
            <span class="small soft">{{ e.about }}, {{ e.megabytes }} MB</span>
          </button>
          <PhotoCredit :example="e" class="credit" />
        </li>
      </ul>
    </section>

    <section class="tips" aria-labelledby="tips">
      <h2 id="tips">Photos that work</h2>
      <ol>
        <li>
          <svg viewBox="0 0 96 64" aria-hidden="true"><ellipse cx="48" cy="38" rx="40" ry="16" /><path class="obj" d="M48 22l11 6v13l-11 6-11-6V28z" /><circle v-for="i in 12" :key="i" class="dot" :cx="48 + 40 * Math.cos((i * Math.PI) / 6)" :cy="38 + 16 * Math.sin((i * Math.PI) / 6)" r="2.6" /></svg>
          <h3>Go all the way around</h3>
          <p class="small soft">Two circles, one level with the object and one looking down.</p>
        </li>
        <li>
          <svg viewBox="0 0 96 64" aria-hidden="true"><rect x="12" y="14" width="44" height="36" rx="3" /><rect x="26" y="14" width="44" height="36" rx="3" /><rect class="obj" x="26" y="14" width="30" height="36" /></svg>
          <h3>Overlap each photo</h3>
          <p class="small soft">Move a small step at a time. Keep the whole object in view.</p>
        </li>
        <li>
          <svg viewBox="0 0 96 64" aria-hidden="true"><path d="M8 50h80M8 42h80M20 36v20M36 36v20M52 36v20M68 36v20" /><path class="obj" d="M48 12l13 7v16l-13 7-13-7V19z" /></svg>
          <h3>Use a patterned surface</h3>
          <p class="small soft">A cutting mat or newspaper helps. Avoid shiny, clear and plain white things.</p>
        </li>
      </ol>
      <details v-if="!live.ready" class="how">
        <summary>Scan with an iPhone Pro’s LiDAR</summary>
        <p>Safari doesn’t let web pages use LiDAR. A free scanning app saves the scan, and this app does the rest.</p>
        <ol class="steps">
          <li>Install 3d Scanner App or Stray Scanner from the App Store. Both are free and made by others.</li>
          <li>Walk slowly around the object, about 1 meter away, and look at it from above too.</li>
          <li>In 3d Scanner App, share the scan as All Data. In Stray Scanner, share the recording’s folder as a zip file.</li>
          <li>Come back here and choose that file.</li>
        </ol>
        <p class="soft">The model comes out at its real size. LiDAR sees details down to about 1 centimeter, so it suits things larger than a shoebox. For small things, build from the photos in the same scan and let LiDAR set the size.</p>
      </details>
    </section>
    <StorageDialog v-if="storing" @close="storing = false" />
  </div>
</template>

<style scoped>
.page { width: 100%; max-width: 1040px; margin: 0 auto; padding: var(--s7) max(var(--s4), env(safe-area-inset-left)) var(--s8); display: grid; gap: var(--s7); }
h1 { font-size: clamp(1.75rem, 1.2rem + 2.4vw, 2.5rem); max-width: 20ch; }
.lead { margin: var(--s2) 0 var(--s5); }
.drop {
  border: 2px dashed color-mix(in srgb, var(--mat) 55%, var(--line));
  border-radius: var(--r2);
  background: var(--panel);
  padding: var(--s7) var(--s4);
  display: flex; flex-direction: column; align-items: center; gap: var(--s4); text-align: center;
}
.drop.over { background: var(--mat-wash); border-color: var(--mat); }
.drop h2 { font-size: 1.25rem; }
.choose { justify-content: center; }
progress { width: min(100%, 320px); height: 8px; accent-color: var(--mat); }
.recent, .tips { display: grid; gap: var(--s4); }
.cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(168px, 1fr)); gap: var(--s4); }
.card { background: var(--panel); border: 1px solid var(--line); border-radius: var(--r2); overflow: hidden; display: flex; flex-direction: column; align-items: start; }
.open { all: unset; cursor: pointer; display: flex; flex-direction: column; width: 100%; padding-bottom: var(--s1); }
.open:focus-visible { outline: 3px solid var(--mat); outline-offset: -3px; }
.open img { width: 100%; aspect-ratio: 4 / 3; object-fit: cover; background: var(--well); margin-bottom: var(--s2); }
.open span { padding-inline: var(--s3); }
.name { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.cards.wide { grid-template-columns: repeat(auto-fill, minmax(min(100%, 280px), 1fr)); }
.credit { padding: var(--s1) var(--s3) var(--s3); }
.open:disabled { opacity: 0.45; cursor: not-allowed; }
.sure { padding: var(--s1); }
.tips ol { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: var(--s5); }
.tips li { display: grid; gap: var(--s1); }
.how { border-top: 1px solid var(--line); max-width: 68ch; }
.how summary { min-height: var(--target); display: flex; align-items: center; gap: var(--s4); cursor: pointer; font-weight: 600; }
.how summary::after { content: '+'; margin-left: auto; font-size: 1.25rem; color: var(--soft); }
.how[open] summary::after { content: '\2212'; }
.tips .steps { display: grid; grid-template-columns: 1fr; gap: var(--s2); margin: var(--s3) 0; padding-left: 1.4em; list-style: decimal; }
.tips .steps li { display: list-item; }
.tips svg { width: 96px; height: 64px; margin-bottom: var(--s2); fill: none; stroke: var(--mat); stroke-width: 1.6; stroke-linejoin: round; }
.tips .obj { fill: var(--mark); fill-opacity: 0.5; stroke: var(--mark); }
.tips .dot { fill: var(--mat); stroke: none; }
@media (max-width: 719px) { .page { padding-top: var(--s5); gap: var(--s6); } .drop { padding-block: var(--s6); } }
</style>
