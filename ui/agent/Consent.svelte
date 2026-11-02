<script lang="ts">
  // Poste personnel (SPEC.md, DIFF-4, COMM-2) : l'enseignant ne montre
  // l'écran de l'élève qu'avec son accord, demandé à chaque diffusion.
  // Sans accord, rien n'est diffusé.
  import { invoke } from '@tauri-apps/api/core';
  import Icon from '$shared/Icon.svelte';
  import { comm } from './comm.svelte';

  const sharing = $derived(comm.v?.sharing ?? null);
</script>

{#if sharing?.asking}
  <div class="card" role="alertdialog" aria-labelledby="c-title" data-tauri-drag-region>
    <h1 id="c-title" data-tauri-drag-region><Icon name="cast" size={18} />Montrer votre écran ?</h1>
    <p>{sharing.teacher} souhaite montrer votre écran à la classe. Rien n'est montré sans votre accord, et vous saurez tout le temps que votre écran est partagé.</p>
    <div class="foot">
      <button type="button" class="btn" onclick={() => invoke('consent', { accept: false })}>Refuser</button>
      <button type="button" class="btn primary" onclick={() => invoke('consent', { accept: true })}>Accepter</button>
    </div>
  </div>
{/if}

<style>
  .card { min-height: 100vh; padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; border: 2px solid var(--accent); border-radius: 12px; }
  h1 { margin: 0; font-size: 16px; display: flex; align-items: center; gap: 8px; color: var(--accent); }
  p { margin: 0; font-size: 15px; }
  .foot { margin-top: auto; display: flex; justify-content: flex-end; gap: 8px; }
</style>
