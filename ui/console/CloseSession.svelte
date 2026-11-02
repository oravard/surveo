<script lang="ts">
  // Clôturer : action de grande portée, confirmée en énonçant sa portée
  // (SPEC.md, RETOUR-4, SEANCE-5).
  import { ui, call, selection } from './store.svelte';
  import Dialog from './Dialog.svelte';

  let { onclose }: { onclose: () => void } = $props();

  const n = (ui.view!.room?.stations ?? []).filter((s) => s.state === 'in_session').length;
  const s = ui.view!.session;
  const files = !!s && (s.files.length > 0 || s.tps.length > 0);
  // Diffusion et conversations disparaissent avec la séance (DIFF-5, CHAT-6).
  const cast = !!s?.cast;
  const chats = !!s && s.chats.length > 0;

  async function confirm() {
    if (await call('close_session')) {
      selection.clear();
      onclose();
    }
  }
</script>

<Dialog title="Clôturer la séance ?" {onclose}>
  <p>
    {n === 0
      ? 'Aucun poste n’est dans la séance.'
      : `Les ${n} poste${n > 1 ? 's' : ''} de la séance reviendront à leur état d'origine : écrans repris, filtrage web levé, applications de nouveau permises${files ? ', fichiers distribués retirés' : ''}.`}
    Un poste injoignable y reviendra de lui-même.
    {#if cast && chats}La diffusion s'arrêtera et les conversations seront effacées.{:else if cast}La diffusion s'arrêtera.{:else if chats}Les conversations seront effacées.{/if}
  </p>
  <div class="row">
    <button type="button" class="btn ghost" onclick={onclose}>Annuler</button>
    <button type="button" class="btn primary" onclick={confirm}>Clôturer la séance</button>
  </div>
</Dialog>
