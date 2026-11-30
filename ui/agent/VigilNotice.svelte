<script lang="ts">
  // Information de l'élève à l'entrée d'une séance où ce qu'il écrit est
  // analysé (SPEC.md, SENS-4, SENS-16). Elle se ferme par « J'ai compris ».
  import { invoke } from '@tauri-apps/api/core';
  import Icon from '$shared/Icon.svelte';

  let teacher = $state('');
  invoke<string | null>('vigil_teacher').then((t) => (teacher = t ?? "l'enseignant"));
</script>

<div class="card" role="alertdialog" aria-labelledby="v-title" data-tauri-drag-region>
  <h1 id="v-title" data-tauri-drag-region><Icon name="shield" size={18} />Analyse de ce que vous écrivez</h1>
  <p>
    Pendant cette séance, Surveo analyse sur ce poste ce que vous écrivez, pour repérer des propos de harcèlement ou de détresse. Votre texte n'est ni
    transmis ni gardé : seule une alerte, sans votre texte, peut parvenir à {teacher} ou à un adulte de l'établissement. La charte informatique de l'établissement
    en dit plus.
  </p>
  <div class="foot">
    <button type="button" class="btn primary" onclick={() => invoke('vigil_seen')}>J'ai compris</button>
  </div>
</div>

<style>
  .card { min-height: 100vh; padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; border: 2px solid var(--accent); border-radius: 12px; }
  h1 { margin: 0; font-size: 16px; display: flex; align-items: center; gap: 8px; color: var(--accent); }
  p { margin: 0; font-size: 15px; line-height: 1.4; }
  .foot { margin-top: auto; display: flex; justify-content: flex-end; gap: 8px; }
</style>
