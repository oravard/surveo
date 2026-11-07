<script lang="ts">
  // Envoyer un message aux postes visés (SPEC.md, MSG-1 à MSG-4) : il
  // s'affiche au premier plan chez l'élève, avec le nom de l'enseignant,
  // et peut renvoyer à un fichier distribué. Les messages prédéfinis se
  // gèrent dans Préparer ; on en enregistre un d'ici d'un geste.
  import Icon from '$shared/Icon.svelte';
  import { ui, call, toast, guest } from './store.svelte';
  import Pop from './Pop.svelte';

  let { members, scope, onclose }: { members: string[]; scope: string; onclose: () => void } = $props();

  const MAX = 1000;
  const presets = $derived(ui.view!.library.messages);
  // Seule la responsable renvoie à un fichier qu'elle a distribué.
  const files = $derived(guest() ? [] : (ui.view!.session?.files ?? []));
  let text = $state('');
  let file = $state('');

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (await call('send_message', { members, text, file: file || null })) onclose();
  }

  async function keep() {
    if (await call('save_preset', { id: '', text })) toast({ text: 'Message prédéfini enregistré', detail: 'Il vous suit d’une salle à l’autre ; modifiez-le dans Préparer.', warning: false });
  }
</script>

<Pop title={`Message à ${scope}`} sub="Il s'affiche au premier plan chez l'élève, avec votre nom ; il reste ensuite dans sa conversation. Un poste absent le reçoit à son retour." {onclose}>
  <form onsubmit={submit} class="form">
    {#if presets.length}
      <div class="chips">
        {#each presets as p (p.id)}<button type="button" onclick={() => (text = p.text)}>{p.text}</button>{/each}
      </div>
    {/if}
    <textarea bind:value={text} aria-label="Texte du message" placeholder="Écrire un message…" maxlength={MAX}
      onkeydown={(e) => e.key === 'Enter' && !e.shiftKey && (e.preventDefault(), e.currentTarget.form?.requestSubmit())}></textarea>
    {#if files.length}
      <label class="file"><Icon name="file" size={15} />Renvoyer à un fichier distribué
        <select bind:value={file}>
          <option value="">aucun</option>
          {#each files as f (f.id)}<option value={f.id}>{f.name}</option>{/each}
        </select>
      </label>
    {/if}
    <div class="row">
      <span class="note grow">{text.length > MAX * 0.8 ? `${text.length}/${MAX} caractères` : ''}</span>
      <button type="button" class="btn ghost" onclick={keep} disabled={!text.trim() || presets.some((p) => p.text === text.trim())}>Enregistrer comme prédéfini</button>
      <button type="button" class="btn ghost" onclick={onclose}>Annuler</button>
      <button class="btn primary" disabled={!text.trim()}><Icon name="msg" size={15} />Envoyer</button>
    </div>
  </form>
</Pop>

<style>
  .form { display: flex; flex-direction: column; gap: 10px; }
  .file { display: flex; align-items: center; gap: 8px; font-size: 14px; flex-wrap: wrap; }
  .file select { border: 1px solid var(--line); border-radius: 8px; padding: 5px 8px; background: var(--surface); }
  .grow { flex: 1; align-self: center; }
</style>
