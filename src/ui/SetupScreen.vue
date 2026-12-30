<script setup>
import { computed, onMounted, ref } from 'vue'
import OrbitRing from './OrbitRing.vue'
import PhotoCredit from './PhotoCredit.vue'
import { getExample } from '../examples.js'
import QualityPicker from './QualityPicker.vue'
import CutoutPicker from './CutoutPicker.vue'
import LeverPanel from './LeverPanel.vue'
import Icon from './Icon.vue'
import PhotoViewer from './PhotoViewer.vue'
import { graphicsCard } from '../engine/device.js'
import { addFiles, app, build, depthOnly, openBuild, plan, setOption, setQuality, thumbUrl, toggleItem, tooFew, usedCount } from '../store/app.js'

const quality = computed({ get: () => app.scan.quality, set: setQuality })
const isVideo = computed(() => app.scan.kind === 'video')
const left = computed(() => plan.value.filter((p) => !p.use && !p.spare).length)
const spare = computed(() => plan.value.filter((p) => p.spare).length)
const more = ref(null)
const large = ref(null)
const last = computed(() => app.scan.builds[app.scan.builds.length - 1])
const isLidar = computed(() => app.scan.kind === 'lidar')
const alone = computed(() => depthOnly(app.scan))
const word = computed(() => (alone.value ? 'depth pictures' : isVideo.value ? 'frames' : 'photos'))
const SOURCES = [
  { id: 'lidar', name: 'LiDAR only', about: 'Ready in seconds, details of about 1 cm. Works on plain surfaces.' },
  { id: 'photos', name: 'Photos and LiDAR', about: 'Fine detail from the photos. LiDAR sets the real size and fills what the photos miss.' },
]
const add = (e) => {
  if (e.target.files.length) addFiles(e.target.files, { into: app.scan })
  e.target.value = ''
}
const slow = ref(false)
onMounted(async () => {
  const card = await graphicsCard()
  slow.value = !card || card.software
})
const describe = (p, i) => `${isVideo.value ? 'Frame' : 'Photo'} ${i + 1}${p.use ? '' : `, left out${p.reason ? `: ${p.reason}` : ''}`}`
const example = computed(() => getExample(app.scan?.example))
</script>

<template>
  <div class="panes">
    <section class="shots" aria-labelledby="shots">
      <div class="row spread head">
        <div>
          <h2 id="shots">{{ usedCount }} {{ word }} will be used</h2>
          <p class="small soft">
            <template v-if="left">{{ left }} left out. </template><template v-if="spare">{{ spare }} more wait for a higher quality. </template><template v-if="alone">These photos only add color.</template><template v-else>Select a {{ isVideo ? 'frame' : 'photo' }} to see it large. Its tick leaves it out or brings it back.</template>
          </p>
        </div>
        <template v-if="!isVideo && !isLidar">
          <button class="button" @click="more.click()"><Icon name="photo" />Add photos</button>
          <input ref="more" class="sr" type="file" accept="image/*" multiple tabindex="-1" aria-label="Add photos" @change="add" />
        </template>
      </div>
      <p v-if="app.reading" role="status" class="note">{{ app.reading.label }}: {{ Math.round(app.reading.fraction * 100) }}%</p>
      <PhotoCredit v-if="example" :example="example" />
      <ul class="grid">
        <li v-for="(p, i) in plan" :key="p.key">
          <button class="shot" :class="{ out: !p.use }" :aria-label="`Look at ${describe(p, i)}`" @click="large = p.key">
            <img :src="thumbUrl(p)" alt="" loading="lazy" decoding="async" />
            <span v-if="!p.use && !p.spare" class="why small">{{ p.reason || 'Left out' }}</span>
          </button>
          <button v-if="!p.spare && !alone" class="tick" role="checkbox" :aria-checked="p.use" :aria-label="`Use ${isVideo ? 'frame' : 'photo'} ${i + 1}`" :title="p.use ? 'Leave it out' : 'Use it'" @click="toggleItem(p.key)"><span><Icon name="check" :size="16" /></span></button>
        </li>
      </ul>
    </section>

    <aside class="side stack loose" aria-label="Build settings">
      <OrbitRing :items="plan" :label="`${usedCount} ${word} around the object`" class="ring">
        <strong class="count num">{{ usedCount }}</strong><span class="small soft">{{ word }}</span>
      </OrbitRing>
      <fieldset v-if="isLidar" class="from">
        <legend>Build from</legend>
        <label v-for="o in SOURCES" :key="o.id" class="check">
          <input type="radio" name="from" :value="o.id" :checked="alone === (o.id === 'lidar')" @change="setOption('from', o.id)" />
          <span>{{ o.name }}<small class="soft">{{ o.about }}</small></span>
        </label>
      </fieldset>
      <QualityPicker v-model="quality" />
      <CutoutPicker v-if="!alone" :slow="slow" />
      <p v-if="tooFew && !alone" class="note small"><strong>Only {{ usedCount }} {{ word }}.</strong> Fewer than 20 often leaves holes. You can still try a Preview.</p>
      <p v-if="slow && !alone" class="note small"><strong>This browser isn’t using a graphics card.</strong> Builds still work, but Medium and above can take an hour or more. Try current Chrome or Edge.</p>
      <button class="button main big" :disabled="usedCount < 3 || !!app.reading" @click="build">Create model</button>
      <button v-if="last" class="button" @click="openBuild(last.id)">Back to the last model</button>
      <details>
        <summary>Advanced</summary>
        <div class="stack tight">
          <p class="small soft">The quality level sets everything below. Change something only when a result isn’t right.</p>
          <label class="check"><input type="checkbox" :checked="app.scan.options.removeTable" @change="setOption('removeTable', $event.target.checked)" /><span>Remove the table<small class="soft">Keeps only the object in the middle</small></span></label>
          <label class="check"><input type="checkbox" :checked="app.scan.options.flatBase" :disabled="!app.scan.options.removeTable" @change="setOption('flatBase', $event.target.checked)" /><span>Flat, closed base<small class="soft">Ready to stand on a print bed</small></span></label>
          <label v-if="!alone" class="check"><input type="checkbox" :checked="app.scan.options.still" @change="setOption('still', $event.target.checked)" /><span>The object turned, not the camera<small class="soft">For a turntable. Paints over the background, which would say nothing moved</small></span></label>
          <LeverPanel :alone="alone" />
        </div>
      </details>
    </aside>
    <PhotoViewer v-if="large" :start="large" :word="isVideo ? 'Frame' : 'Photo'" @close="large = null" />
  </div>
</template>

<style scoped>
.panes { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) 360px; }
.shots { padding: var(--s5); overflow: auto; display: grid; gap: var(--s4); align-content: start; }
.head { flex-wrap: nowrap; align-items: start; }
.grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(128px, 1fr)); gap: var(--s2); }
.grid li { position: relative; }
.shot { all: unset; box-sizing: border-box; cursor: pointer; position: relative; display: block; width: 100%; border-radius: var(--r1); overflow: hidden; background: var(--well); }
.shot:focus-visible { outline: 3px solid var(--mat); outline-offset: 2px; }
.shot img { width: 100%; aspect-ratio: 4 / 3; object-fit: cover; }
.shot.out img { opacity: 0.28; filter: grayscale(1); }
.shot:hover { box-shadow: 0 0 0 2px var(--mat); }
.tick { all: unset; position: absolute; top: 0; right: 0; width: 40px; height: 40px; display: grid; place-items: center; cursor: pointer; }
.tick span { width: 22px; height: 22px; display: grid; place-items: center; border-radius: 50%; border: 2px solid #fff; background: rgb(0 0 0 / 0.4); color: transparent; box-shadow: 0 0 2px rgb(0 0 0 / 0.5); }
.tick:hover span { transform: scale(1.12); color: rgb(255 255 255 / 0.7); }
.tick[aria-checked='true'] span { background: var(--mat); color: var(--mat-ink); }
.tick:focus-visible span { outline: 3px solid var(--mat); outline-offset: 2px; }
.why { position: absolute; inset: auto 0 0; padding: 2px var(--s2); background: color-mix(in srgb, var(--panel) 88%, transparent); font-weight: 600; font-size: 0.75rem; }
.side { padding: var(--s5); border-left: 1px solid var(--line); background: var(--panel); overflow: auto; }
.ring { align-self: center; max-width: 168px; flex: none; }
.count { font-size: 2rem; letter-spacing: -0.02em; }
details { border-top: 1px solid var(--line); }
summary { min-height: var(--target); display: flex; align-items: center; cursor: pointer; font-weight: 600; }
summary::after { content: '+'; margin-left: auto; font-size: 1.25rem; color: var(--soft); }
details[open] summary::after { content: '\2212'; }
fieldset.from legend { font-size: 1.125rem; font-weight: 650; padding: 0; margin-bottom: var(--s1); }
.check { display: flex; gap: var(--s3); align-items: start; min-height: var(--target); padding: var(--s1) 0; cursor: pointer; }
.check input { width: 20px; height: 20px; margin: 2px 0 0; accent-color: var(--mat); flex: none; }
.check small { display: block; font-size: 0.875rem; }
@media (max-width: 899px) {
  .panes { flex: none; grid-template-columns: minmax(0, 1fr); align-content: start; }
  .side { order: -1; overflow: visible; border-left: 0; border-bottom: 1px solid var(--line); }
  .shots { overflow: visible; padding: var(--s4); }
  .grid { grid-template-columns: repeat(auto-fill, minmax(96px, 1fr)); }
}
@media (min-width: 560px) and (max-width: 899px) {
  .side { display: grid; grid-template-columns: 168px 1fr; column-gap: var(--s5); }
  .side > :not(.ring) { grid-column: 2; }
  .ring { grid-row: 1 / span 4; align-self: start; }
}
</style>
