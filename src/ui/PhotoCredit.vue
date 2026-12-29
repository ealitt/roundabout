<script setup>
// Who made the example and under which license, as its license asks.
const KINDS = { photos: 'Photos', video: 'Video', lidar: 'Scan' }
defineProps({ example: { type: Object, required: true } })
</script>

<template>
  <p class="small soft">
    {{ KINDS[example.kind] }}: <a :href="example.credit.source" target="_blank" rel="noopener">{{ example.credit.title }}</a> by {{ example.credit.by }},
    <a :href="example.credit.licenseUrl" target="_blank" rel="license noopener">{{ example.credit.license }}</a>. {{ example.credit.changes }}.
    <slot />
  </p>
</template>

<style scoped>
p { overflow-wrap: anywhere; }
a { color: inherit; }
</style>
