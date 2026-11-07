// Petites tournures de texte partagées par les interfaces.

/** « M. Durand », « M. Durand et Mme Martin », « A, B et C ». */
export function andList(names: string[]): string {
  if (names.length <= 1) return names[0] ?? '';
  return `${names.slice(0, -1).join(', ')} et ${names[names.length - 1]}`;
}
