<template>
  <img v-if="kind === 'image'" :src="src" :alt="alt" draggable="false">
  <video v-else-if="kind === 'video'" :src="src" :controls="!thumbnail" :muted="thumbnail"
    playsinline :preload="thumbnail ? 'auto' : 'metadata'" />
  <audio v-else :src="src" controls preload="metadata" />
</template>

<script setup lang="ts">
import type { ReferenceKind } from "./video";
defineProps<{ src: string; kind: ReferenceKind; alt?: string; thumbnail?: boolean }>();
</script>
