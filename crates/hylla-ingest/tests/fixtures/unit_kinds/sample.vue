<template>
  <div class="card">{{ greet() }}</div>
</template>

<script>
export default {
  methods: {
    greet() {
      return "hello";
    },
  },
};

function free() {
  return 1;
}
</script>

<style>
.card {
  color: blue;
}
</style>
