// État de la communication côté élève (SPEC.md, chap. 4), commun aux
// fenêtres de l'agent : publié par le cœur Rust (événement `comm`), et
// l'image de la diffusion (`cast-frame`, servie par le protocole `cast`).
import { invoke, convertFileSrc } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { CommView } from '$shared/bindings/CommView';

export const comm = $state({ v: null as CommView | null, frame: 0 });

invoke<CommView | null>('comm_state').then((v) => (comm.v = comm.v ?? v));
listen<CommView>('comm', (e) => (comm.v = e.payload));
listen('cast-frame', () => comm.frame++);

/** Adresse de la dernière image de la diffusion. */
export function castSrc(n: number): string {
  return `${convertFileSrc('frame', 'cast')}?n=${n}`;
}
