// Every way a build can stop, in words a student can act on.
export const PROBLEMS = {
  'no-example': { title: 'The example didn’t load', body: 'Examples come from the web the first time. Check your connection and try again.' },
  cancelled: { title: 'Stopped', body: 'Your photos are still here. Press Create model to start again.' },
  unreadable: {
    title: 'These photos can’t be opened here',
    body: 'Use JPEG or PNG. For iPhone HEIC photos, open the app in Safari, or export them from Photos as JPEG.',
  },
  'bad-video': {
    title: 'This video can’t be opened here',
    body: 'Try an MP4 recorded as H.264. On an iPhone: Settings, Camera, Formats, Most Compatible.',
  },
  'bad-recording': {
    title: 'This LiDAR scan can’t be opened here',
    body: 'Export it as All Data from 3d Scanner App, or share the whole recording from Stray Scanner, and add the zip file or the folder.',
  },
  'no-features': {
    title: 'There isn’t enough detail to follow',
    body: 'Shiny, clear and plain surfaces give nothing to track. Add removable matte spray, tape marks or a patterned mat under the object, then take new photos.',
  },
  'no-matches': {
    title: 'The photos don’t overlap enough',
    body: 'Neighboring photos should share most of the view. Move a small step between photos and go all the way around.',
  },
  'no-cameras': {
    title: 'The photos don’t join into one scene',
    body: 'Go around the object in one steady circle, keep it still, and leave a patterned surface in view.',
  },
  'no-depth': {
    title: 'The photos fit, but no depth came out',
    body: 'Less detail was tried too. Delete old scans to make room, use a lower quality, or take photos in even light from two heights.',
  },
  'no-object': {
    title: 'The object couldn’t be told apart from the table',
    body: 'Turn off Remove table under Advanced, build again, then crop the model by hand.',
  },
  'no-model': {
    title: 'The outline step didn’t load',
    body: 'It loads from the web the first time. Check your connection, or set Cut out the object to Off.',
  },
  'no-word': {
    title: 'Nothing in the photos matched that word',
    body: 'Try a plainer word, like “pot” or “figure”, or point at the object in one photo.',
  },
  'no-pick': {
    title: 'The object couldn’t be followed from that photo',
    body: 'Point at it in a photo that shows all of it, near the middle.',
  },
  'photos-disagree': {
    title: 'The photos don’t agree with each other',
    body: 'The object, or things around it, probably moved between photos. If you turned it over partway, use only the photos from one side.',
  },
  'no-surface': { title: 'The surface couldn’t be built', body: 'Try one quality level lower, or add photos from more angles.' },
  memory: {
    title: 'This device ran out of memory',
    body: 'Close other tabs and use a lower quality. A laptop with 16 GB handles High.',
  },
  timeout: { title: 'The photos took too long to open', body: 'Try again with fewer photos.' },
  storage: { title: 'There isn’t enough free storage', body: 'Clear old scans under Storage on the first screen, or free some space on this device.' },
  unknown: { title: 'Something went wrong', body: 'Your photos are still here. Try again, or use a lower quality.' },
}

export class ScanError extends Error {
  constructor(code, detail = '') {
    super(PROBLEMS[code]?.title ?? code)
    this.code = PROBLEMS[code] ? code : 'unknown'
    this.detail = detail
  }
}

export function toScanError(err) {
  if (err instanceof ScanError) return err
  const text = String(err?.message ?? err)
  if (err?.name === 'AbortError') return new ScanError('cancelled')
  if (err?.name === 'QuotaExceededError' || /quota/i.test(text)) return new ScanError('storage', text)
  if (/memory|allocation|Array buffer|out of bounds/i.test(text)) return new ScanError('memory', text)
  return new ScanError('unknown', text)
}
