/**
 * The key of the frames a stack was built from. A stack made on a comet
 * uses its star stack's frames, so its key loses the comet part: "comet"
 * alone, or "|comet" after the star stack's exposure group.
 */
export function inputChannelKey(key: string): string {
  if (!key.startsWith('[')) return key;
  const [targetId, filterName, exposureKey] = JSON.parse(key) as [number, string, string];
  if (exposureKey === 'comet') return `${targetId}:${filterName}`;
  if (exposureKey.endsWith('|comet')) {
    return JSON.stringify([targetId, filterName, exposureKey.slice(0, -'|comet'.length)]);
  }
  return key;
}
