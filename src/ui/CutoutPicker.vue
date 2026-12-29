<script setup>
// How the build finds the object. Off keeps the build light; the other three load SAM 2.
import { computed, ref } from 'vue'
import PointDialog from './PointDialog.vue'
import { app, plan, setCutout, thumbUrl } from '../store/app.js'

defineProps({ slow: Boolean })
const WAYS = [
  { id: 'off', name: 'Off', about: '' },
  { id: 'auto', name: 'Find it for me', about: 'Works when the object sits in the middle of the photos.' },
  { id: 'photo', name: 'I’ll point at it', about: 'One click on one photo. Best for cluttered places.' },
  { id: 'word', name: 'I’ll name it', about: 'One or two English words, like “clay pot”.' },
]
const hint = computed(() => app.scan.options.cutout ?? { by: 'off' })
const way = ref(hint.value.by)
const word = ref(hint.value.word ?? '')
const pointing = ref(false)
const shown = computed(() => WAYS.find((w) => w.id === way.value))
const photo = computed(() => hint.value.by === 'photo' && plan.value.find((p) => p.key === hint.value.photo))
function choose(id) {
  way.value = id
  if (id === 'off' || id === 'auto') setCutout({ by: id })
  // Until there is a word or a point, nothing is cut out.
  else if (id === 'word') setCutout(word.value.trim() ? { by: 'word', word: word.value.trim() } : { by: 'off' })
  else if (hint.value.by !== 'photo') {
    setCutout({ by: 'off' })
    pointing.value = true
  }
}
function named(e) {
  word.value = e.target.value
  setCutout(word.value.trim() ? { by: 'word', word: word.value.trim() } : { by: 'off' })
}
function pointed(result) {
  setCutout({ by: 'photo', ...result })
  pointing.value = false
}
</script>

<template>
  <div class="stack tight cutout">
    <label for="cutout">Cut out the object</label>
    <select id="cutout" class="field" :value="way" aria-describedby="cutout-about" @change="choose($event.target.value)">
      <option v-for="w in WAYS" :key="w.id" :value="w.id">{{ w.name }}</option>
    </select>
    <div v-if="way === 'word'">
      <label class="sr" for="cutout-word">What is the object?</label>
      <input id="cutout-word" class="field" type="text" autocomplete="off" autocapitalize="none" maxlength="60" placeholder="clay pot" :value="word" @input="named" />
    </div>
    <button v-if="way === 'photo'" type="button" class="button pick" @click="pointing = true">
      <img v-if="photo" :src="thumbUrl(photo)" alt="" />{{ photo ? 'Change where you pointed' : 'Point at the object' }}
    </button>
    <p id="cutout-about" class="small soft">
      <template v-if="way === 'off'">Turn it on for a busy background, a plain object, or a top no photo saw.</template>
      <template v-else>{{ shown.about }} Loads {{ way === 'word' ? 'about 270' : '77' }} MB the first time.<template v-if="slow"> Adds about two minutes without a graphics card.</template></template>
    </p>
    <PointDialog v-if="pointing" :start="hint.by === 'photo' ? hint : null" @done="pointed" @close="pointing = false" />
  </div>
</template>

<style scoped>
label { font-size: 1.125rem; font-weight: 650; }
.pick { justify-content: start; }
.pick img { width: 44px; height: 33px; object-fit: cover; border-radius: 4px; }
</style>
