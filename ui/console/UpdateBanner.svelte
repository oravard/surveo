<script lang="ts">
  // Mise à jour d'une console jointe (SPEC.md, MAJ-10, MAJ-11), dans tous
  // les espaces : téléchargement, version prête qu'on installe en
  // redémarrant, ou console qui ne peut plus rien faire avec le relais et
  // attend sa mise à jour.
  import Icon from '$shared/Icon.svelte';
  import { ui, call } from './store.svelte';

  const upd = $derived(ui.view!.console_update);
</script>

{#if upd}
  <div class="banner" class:alert={upd.warning || upd.blocking} role="status">
    <Icon name="up" />
    <span class="grow">
      <b>{upd.text}</b>{#if upd.blocking && !upd.warning} · Cette console ne peut plus travailler avec la console qui porte le relais ; elle redémarre d'elle-même une fois à jour.{/if}
    </span>
    {#if upd.can_restart}<button type="button" class="btn primary" onclick={() => call('restart_for_update')}>Redémarrer pour l'installer</button>{/if}
  </div>
{/if}

<style>
  .banner {
    display: flex; flex-wrap: wrap; align-items: center; gap: 6px 12px; padding: 7px 12px; border-radius: 10px; font-size: 14px;
    border: 1px solid color-mix(in srgb, var(--accent) 40%, transparent); background: var(--accent-soft);
  }
  .banner :global(.ic) { color: var(--accent); }
  .banner.alert { background: var(--restrict-soft); border-color: color-mix(in srgb, var(--restrict) 40%, transparent); }
  .banner.alert :global(.ic) { color: var(--restrict); }
  .banner .btn :global(.ic) { color: inherit; }
  .grow { flex: 1; }
</style>
