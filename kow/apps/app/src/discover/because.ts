/** "Because you watched Silo, Severance, and Foundation": why a title or a row of them is suggested. */
export function becauseText(titles: string[]): string {
  return `Because you watched ${new Intl.ListFormat('en', { type: 'conjunction' }).format(titles)}`
}
