<script setup>
// The live LiDAR scan: the camera picture, with the shape found so far drawn on it.
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import OrbitRing from './OrbitRing.vue'
import { aim, finish, live, SIZES, start, stop } from '../lidar/live.js'
import { finishLive, leaveLive } from '../store/app.js'

const canvas = ref(null)
const seen = computed(() => live.sides.filter(Boolean).length)
const ring = computed(() => live.sides.map((use) => ({ use })))
let ctx = null

const EDGES = [[0, 1], [1, 3], [3, 2], [2, 0], [4, 5], [5, 7], [7, 6], [6, 4], [0, 4], [1, 5], [2, 6], [3, 7]]
async function draw({ frame, points, box }) {
  const picture = await createImageBitmap(frame.photo)
  if (!canvas.value) return picture.close()
  const { R, t } = frame
  // A phone held upright still sends its picture sideways.
  const sideways = Math.abs(R[0][1]) > Math.abs(R[1][1])
  const turns = sideways ? (R[0][1] > 0 ? 3 : 1) : R[1][1] > 0 ? 2 : 0
  const [w, h] = [picture.width, picture.height]
  const c = canvas.value
  const [cw, ch] = sideways ? [h, w] : [w, h]
  if (c.width !== cw || c.height !== ch) [c.width, c.height] = [cw, ch]
  ctx ??= c.getContext('2d')
  ctx.setTransform(1, 0, 0, 1, cw / 2, ch / 2)
  ctx.rotate((turns * Math.PI) / 2)
  ctx.translate(-w / 2, -h / 2)
  ctx.drawImage(picture, 0, 0)
  picture.close()
  const [fx, fy, cx, cy] = frame.lens.map((v, i) => (v * (i % 2 ? h : w)) / frame.at[i % 2])
  const project = (x, y, z) => {
    const d = R[2][0] * x + R[2][1] * y + R[2][2] * z + t[2]
    if (d < 0.05) return null
    return [(fx * (R[0][0] * x + R[0][1] * y + R[0][2] * z + t[0])) / d + cx, (fy * (R[1][0] * x + R[1][1] * y + R[1][2] * z + t[1])) / d + cy]
  }
  if (points) {
    const eye = [0, 1, 2].map((i) => -(R[0][i] * t[0] + R[1][i] * t[1] + R[2][i] * t[2]))
    ctx.fillStyle = '#37b797'
    ctx.globalAlpha = 0.75
    const step = Math.max(1, Math.floor(points.count / 20_000))
    const dot = Math.max(1.5, w / 320)
    for (let i = 0; i < points.count; i += step) {
      const [x, y, z] = [points.pos[i * 3], points.pos[i * 3 + 1], points.pos[i * 3 + 2]]
      // Only what faces the camera.
      if (points.nrm[i * 3] * (eye[0] - x) + points.nrm[i * 3 + 1] * (eye[1] - y) + points.nrm[i * 3 + 2] * (eye[2] - z) <= 0) continue
      const p = project(x, y, z)
      if (p) ctx.fillRect(p[0], p[1], dot, dot)
    }
    ctx.globalAlpha = 1
  }
  if (box) {
    const corners = Array.from({ length: 8 }, (_, k) => project(...box.center.map((v, a) => v + (k & (1 << a) ? 1 : -1) * box.half)))
    ctx.strokeStyle = '#f5b54a'
    ctx.lineWidth = Math.max(1.5, w / 300)
    ctx.beginPath()
    for (const [a, b] of EDGES) if (corners[a] && corners[b]) {
      ctx.moveTo(...corners[a])
      ctx.lineTo(...corners[b])
    }
    ctx.stroke()
  }
}

onMounted(() => aim(draw))
onBeforeUnmount(() => live.state !== 'off' && stop())
const done = () => finishLive(finish())
</script>

<template>
  <div class="live">
    <canvas ref="canvas" role="img" aria-label="Camera picture with the shape found so far" />
    <p class="hint" role="status">{{ live.hint }}</p>
    <div class="controls">
      <template v-if="live.state === 'aim'">
        <fieldset class="sizes">
          <legend class="sr">Size of the object</legend>
          <label v-for="s in SIZES" :key="s.id" :class="{ on: live.size === s.id }">
            <input v-model="live.size" type="radio" name="size" :value="s.id" class="sr" /><span>{{ s.label }}</span><small>{{ s.about }}</small>
          </label>
        </fieldset>
        <div class="row">
          <button class="button" @click="leaveLive">Cancel</button>
          <button class="button main grow" @click="start">Start</button>
        </div>
      </template>
      <div v-else class="row going">
        <OrbitRing :items="ring" :label="`${seen} of ${live.sides.length} sides seen`" class="ring"><span class="num small">{{ live.frames }}</span></OrbitRing>
        <button class="button" @click="leaveLive">Cancel</button>
        <button class="button main grow" :disabled="live.frames < 3" @click="done">Finish</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.live { position: relative; height: 100%; min-height: 0; background: #111615; overflow: hidden; }
canvas { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
.hint { position: absolute; inset: var(--s4) var(--s4) auto; padding: var(--s2) var(--s4); border-radius: var(--r2); background: var(--panel); text-align: center; font-weight: 600; }
.controls { position: absolute; inset: auto 0 0; padding: var(--s4) var(--s4) max(var(--s4), env(safe-area-inset-bottom)); background: var(--panel); border-top: 1px solid var(--line); display: grid; gap: var(--s3); }
.row { display: flex; gap: var(--s3); align-items: center; }
.grow { flex: 1; }
.going .ring { width: 72px; flex: none; }
.sizes { display: grid; grid-template-columns: repeat(3, 1fr); border: 1px solid var(--soft); border-radius: var(--r1); overflow: hidden; }
.sizes label { display: grid; place-items: center; align-content: center; min-height: 52px; text-align: center; font-weight: 600; cursor: pointer; }
.sizes label + label { border-left: 1px solid var(--line); }
.sizes small { font-weight: 400; font-size: 0.8125rem; }
.sizes .on { background: var(--mat); color: var(--mat-ink); }
.sizes label:has(:focus-visible) { outline: 3px solid var(--mat); outline-offset: -3px; }
</style>
