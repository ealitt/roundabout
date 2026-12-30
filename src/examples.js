// Real scans that come with the app, each under an open license: photos, a video, and a LiDAR
// recording. `kind` says which. The list is shared with the desktop app. The files are in
// public/examples/<id>/ and load only when someone picks one. Credits: public/examples/CREDITS.md.
import shared from '../shared/examples.json'

const numbered = (n) => Array.from({ length: n }, (_, i) => `${String(i + 1).padStart(3, '0')}.jpg`)
export const EXAMPLES = shared.examples.map((e) => ({ ...e, files: Array.isArray(e.files) ? e.files : numbered(e.files) }))

export const getExample = (id) => EXAMPLES.find((e) => e.id === id)
export const creditLine = ({ credit: c }) => `${c.title} by ${c.by}. ${c.license}. ${c.changes}.`
export const exampleUrl = (id, file) => new URL(`examples/${id}/${file}`, document.baseURI).href
