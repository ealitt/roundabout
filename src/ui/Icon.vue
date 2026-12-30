<script setup>
import shared from '../../shared/icons.json'
defineProps({ name: String, size: { type: Number, default: 20 } })
const at = (n) => shared.icons[n]
</script>

<template>
  <svg class="icon" :width="size" :height="size" viewBox="0 0 24 24" aria-hidden="true">
    <path v-for="p in at(name).fills" :key="p" :d="p" class="full" />
    <path v-for="p in at(name).lines" :key="p" :d="p" />
    <circle v-for="c in at(name).rings" :key="`r${c}`" :cx="c[0]" :cy="c[1]" :r="c[2]" />
    <circle v-for="c in at(name).dots" :key="`d${c}`" :cx="c[0]" :cy="c[1]" :r="c[2]" class="full" />
  </svg>
</template>

<style scoped>
.icon { flex: none; display: block; fill: none; stroke: currentColor; stroke-width: 1.7; stroke-linecap: round; stroke-linejoin: round; }
.full { fill: currentColor; stroke: none; }
</style>
