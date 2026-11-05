<script lang="ts">
  // Diffusion reçue (SPEC.md, DIFF-2, DIFF-6) : l'élève sait d'où elle
  // vient, agrandit la fenêtre, la réduit ou la ferme, et garde la main
  // sur son poste.
  import Icon from '$shared/Icon.svelte';
  import { comm, castSrc } from './comm.svelte';

  const cast = $derived(comm.v?.cast ?? null);
</script>

<main>
  <header><Icon name="cast" size={16} />{cast ? `${cast.source} partage son écran.` : 'La diffusion est terminée.'}</header>
  <div class="screen">
    {#if cast && comm.frame > 0}
      <img src={castSrc(comm.frame)} alt={`Écran partagé par ${cast.source}`} />
    {:else if cast}
      <p class="note">L'image arrive…</p>
    {/if}
  </div>
</main>

<style>
  :global(body[data-window='cast']) { overflow: hidden; background: #0d1117; }
  main { height: 100vh; display: flex; flex-direction: column; }
  header { display: flex; align-items: center; gap: 8px; padding: 6px 12px; background: var(--bar); color: var(--bar-ink); font-size: 14px; font-weight: 700; }
  .screen { flex: 1; min-height: 0; display: flex; align-items: center; justify-content: center; }
  img { max-width: 100%; max-height: 100%; object-fit: contain; display: block; }
  .note { color: #8b949e; }
</style>
