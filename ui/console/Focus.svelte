<script lang="ts">
  // Vue en grand de l'écran d'un poste (SPEC.md, FOCUS-1 à FOCUS-7), à la
  // place du plan : l'image telle que les élèves la recevraient, ajustée à
  // la place ou en taille réelle, pixel pour pixel (FOCUS-2). L'écran d'un
  // élève ne se montre à la classe que d'ici (FOCUS-4) ; la vue reste
  // ouverte pendant la diffusion (FOCUS-6). Une console jointe regarde
  // sans montrer : la diffusion reste à la responsable (MULTI-8).
  import Icon from '$shared/Icon.svelte';
  import type { StationView } from '$shared/bindings/StationView';
  import { ui, call, focusSrc, guest } from './store.svelte';

  let { station }: { station: StationView } = $props();

  const session = $derived(ui.view!.session!);
  const cast = $derived(session.cast?.source === station.member ? session.cast : null);
  const online = $derived(station.state === 'in_session');

  let real = $state(false);
  /** Largeur de l'image reçue, en pixels de l'écran du poste. */
  let natural = $state(0);

  const waitText = $derived.by(() => {
    if (cast?.share.t === 'asking') return "En attente de l'accord de l'élève : sur un poste personnel, rien ne part sans lui.";
    return 'Image en attente…';
  });
</script>

<section class="stage focus" aria-label={`Écran du poste ${station.number} en grand`}>
  <div class="head">
    <button type="button" class="btn ghost" onclick={() => call('close_focus')} title="Retour au plan (Échap)"><Icon name="back" />Retour au plan</button>
    <h2><span class="mono">Poste {station.number}</span><span class="label">{station.label}</span></h2>
    <div class="tools">
      <button type="button" class="btn" aria-pressed={real} onclick={() => (real = !real)}
        title={real ? "Ajuster l'image à la place disponible" : "Afficher l'image pixel pour pixel, telle qu'elle part vers les élèves"}>
        <Icon name="expand" />{real ? 'Ajuster' : 'Taille réelle'}
      </button>
      {#if guest()}
        <!-- La diffusion relève de la console responsable (MULTI-8). -->
      {:else if cast}
        <button type="button" class="btn" onclick={() => call('stop_cast')}><Icon name="x" />Arrêter la diffusion</button>
      {:else}
        <button type="button" class="btn primary" disabled={!online} onclick={() => call('start_cast', { members: [], source: station.member })}
          title="L'écran de ce poste, à toute la séance ; l'élève en est informé"><Icon name="cast" />Montrer à la classe</button>
      {/if}
    </div>
  </div>
  {#if cast}
    <p class="live" role="status"><Icon name="cast" size={15} />Montré à la classe · <span class="mono">{cast.receiving}/{cast.targets}</span> poste{cast.targets > 1 ? 's' : ''}</p>
  {/if}
  <div class="screen" class:real>
    {#if !online}
      <span class="note wait">{station.state === 'off' ? 'Poste déconnecté : son écran reviendra à son retour.' : "Ce poste n'est plus dans la séance."}</span>
    {:else if station.screen.t === 'unavailable'}
      <span class="note wait"><Icon name="eyeoff" size={15} />Écran non visible : {station.screen.reason}</span>
    {:else if ui.focusFrame > 0}
      <img
        src={focusSrc(ui.focusFrame)}
        alt={`Écran du poste ${station.number}`}
        draggable="false"
        onload={(e) => (natural = (e.currentTarget as HTMLImageElement).naturalWidth)}
        style:width={real && natural ? `${natural / devicePixelRatio}px` : null}
      />
    {:else}
      <span class="note wait">{waitText}</span>
    {/if}
  </div>
</section>

<style>
  .stage {
    min-height: 0; background: var(--surface); border: 1px solid var(--line); border-radius: 12px; box-shadow: var(--shadow);
  }
  .focus { display: flex; flex-direction: column; gap: 8px; padding: 10px 12px 12px; }
  .head { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 12px; }
  h2 { margin: 0; font-size: 17px; display: flex; align-items: baseline; gap: 10px; flex: 1; min-width: 0; }
  .label { font-size: 14px; font-weight: 400; color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .tools { display: flex; gap: 8px; flex-wrap: wrap; }
  .live { margin: 0; display: inline-flex; align-items: center; gap: 6px; font-size: 14px; font-weight: 700; color: var(--ok); }
  .screen {
    flex: 1; min-height: 0; border-radius: 8px; background: var(--surface-2); border: 1px solid var(--line);
    display: flex; align-items: center; justify-content: center; overflow: hidden;
  }
  .screen img { display: block; width: 100%; height: 100%; object-fit: contain; user-select: none; }
  /* Taille réelle : un pixel de l'image par pixel de l'écran, avec
     défilement si elle dépasse (FOCUS-2). */
  .screen.real { overflow: auto; align-items: flex-start; justify-content: flex-start; }
  .screen.real img { height: auto; flex: none; }
  .wait { display: inline-flex; align-items: center; gap: 6px; padding: 16px; text-align: center; }
</style>
