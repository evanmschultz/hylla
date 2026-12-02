<script lang="ts">
  export let name: string = "world";

  function greet(): string {
    return `hello ${name}`;
  }

  class Speaker {
    speak(): string {
      return greet();
    }
  }
</script>

<h1>{greet()}</h1>

{#if name}
  <p>{name}</p>
{/if}

{#each [1, 2] as item}
  <span>{item}</span>
{/each}

<style>
  h1 {
    color: red;
  }
</style>
