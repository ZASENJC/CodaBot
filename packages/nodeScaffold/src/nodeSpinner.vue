<template>
  <spinnerIcon class="nodeSpinner" :size="size" />
</template>

<script setup lang="ts">
import spinnerIcon from "@coda/ui/spinnerIcon";

defineProps<{ size?: number }>();
</script>
