<script setup>
// One photo or frame, large, with the arrow keys to go through the set.
import { computed, onBeforeUnmount, onMounted, ref, shallowReactive, watch } from 'vue'
import { app, depthOnly, photoFile, plan, thumbUrl, toggleItem } from '../store/app.js'
import Icon from './Icon.vue'

const props = defineProps({ start: String, word: { type: String, default: 'Photo' } })
const emit = defineEmits(['close'])
const dialog = ref(null)
const key = ref(props.start)
const at = computed(() => Math.max(0, plan.value.findIndex((p) => p.key === key.value)))
const item = computed(() => plan.value[at.value])
const fixed = computed(() => item.value.spare || depthOnly(app.scan))
const name = computed(() => item.value.name ?? `${props.word} ${at.value + 1}`)
const large = shallowReactive(new Map()) // key → object URL, for this one and its neighbors
const go = (i) => plan.value[i] && (key.value = plan.value[i].key)

let gone = false
watch(
  key,
  async () => {
    const near = [at.value, at.value + 1, at.value - 1].map((i) => plan.value[i]?.key).filter(Boolean)
    for (const [k, url] of large) {
      if (near.includes(k)) continue
      URL.revokeObjectURL(url)
      large.delete(k)
    }
    for (const k of near) {
      if (large.has(k)) continue
      const file = await photoFile(k).catch(() => null)
      if (!file || large.has(k)) continue
      // The person may have gone on meanwhile.
      if (gone || Math.abs(plan.value.findIndex((p) => p.key === k) - at.value) > 1) return
      large.set(k, URL.createObjectURL(file))
    }
  },
  { immediate: true },
)
onMounted(() => dialog.value.showModal())
onBeforeUnmount(() => {
  gone = true
  for (const url of large.values()) URL.revokeObjectURL(url)
})
function keys(e) {
  const to = { ArrowLeft: at.value - 1, ArrowRight: at.value + 1, Home: 0, End: plan.value.length - 1 }[e.key]
  if (to !== undefined) go(to)
  else if (e.key === ' ') {
    if (!fixed.value) toggleItem(key.value)
  } else return
  e.preventDefault()
}
</script>

<template>
  <dialog ref="dialog" :aria-label="`${name}, large`" @close="emit('close')" @keydown="keys" @click.self="dialog.close()">
    <header>
      <strong>{{ name }}</strong>
      <span class="small count num" role="status">{{ at + 1 }} of {{ plan.length }}{{ item.reason ? `, ${item.reason.toLowerCase()}` : '' }}</span>
      <button v-if="!fixed" class="button" :aria-pressed="item.use" title="Leave it out or bring it back (Space)" @click="toggleItem(key)"><Icon :name="item.use ? 'check' : 'close'" />{{ item.use ? 'Used' : 'Left out' }}</button>
      <button class="button quiet only" aria-label="Close" title="Close (Esc)" @click="dialog.close()"><Icon name="close" /></button>
    </header>
    <div class="view">
      <img :key="key" :src="large.get(key) ?? thumbUrl(item)" :alt="name" :class="{ out: !item.use }" />
      <button v-if="at > 0" class="button only step before" aria-label="The one before" title="The one before (left arrow)" @click="go(at - 1)"><Icon name="back" :size="26" /></button>
      <button v-if="at < plan.length - 1" class="button only step after" aria-label="The next one" title="The next one (right arrow)" @click="go(at + 1)"><Icon name="next" :size="26" /></button>
    </div>
  </dialog>
</template>

<style scoped>
/* Light on dark, so that the photo's own colors count. */
dialog { color-scheme: dark; border: 0; border-radius: var(--r2); background: #101514; color: #edf2f1; padding: var(--s3); width: calc(100vw - 48px); height: calc(100dvh - 48px); max-width: none; max-height: none; }
dialog[open] { display: grid; grid-template-rows: auto 1fr; gap: var(--s3); }
dialog::backdrop { background: rgb(0 0 0 / 0.7); }
header { display: flex; align-items: center; gap: var(--s3); min-width: 0; }
header strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; padding-left: var(--s1); }
.count { margin-right: auto; color: #a3b1ae; white-space: nowrap; }
.view { position: relative; min-height: 0; display: grid; place-items: center; }
.view img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
.view .out { opacity: 0.45; }
.step { position: absolute; top: calc(50% - 26px); width: 52px; height: 52px; border-radius: 50%; background: rgb(0 0 0 / 0.55); border-color: transparent; }
.before { left: var(--s2); }
.after { right: var(--s2); }
@media (max-width: 719px) { dialog { width: 100vw; height: 100dvh; border-radius: 0; } }
</style>
