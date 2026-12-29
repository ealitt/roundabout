// Real photo sets that come with the app, each under an open license. The files are in
// public/examples/<id>/ and load only when someone picks one. Credits: public/examples/CREDITS.md.
const CC_BY = { license: 'CC BY 4.0', licenseUrl: 'https://creativecommons.org/licenses/by/4.0/' }
const numbered = (n) => Array.from({ length: n }, (_, i) => `${String(i + 1).padStart(3, '0')}.jpg`)

export const EXAMPLES = [
  {
    id: 'axe',
    name: 'Bronze Age axe',
    about: '54 photos on a turntable',
    kind: 'photos',
    files: numbered(54),
    megabytes: 7,
    size: 'The real axe is about 110 mm from end to end.',
    credit: {
      title: 'Arreton Down socketed axe',
      by: 'Andy Bevan, Chiara Bonacchi, Adi Keinan-Schoonbaert, Dan Pett and Neil Wilkin, for MicroPasts',
      source: 'https://github.com/MicroPasts/socketed-axe-version2',
      ...CC_BY,
      changes: 'Photos made smaller',
    },
  },
  {
    id: 'head',
    name: 'Buddha head',
    about: '67 photos, walking around it',
    kind: 'photos',
    files: numbered(67),
    megabytes: 12,
    size: null,
    credit: {
      title: 'Buddha Dataset',
      by: 'Simone Gasparini, Fabien Castan and Yann Lanthony, for AliceVision',
      source: 'https://github.com/alicevision/dataset_buddha',
      ...CC_BY,
      changes: 'Photos made smaller and saved as JPEG',
    },
  },
]

export const getExample = (id) => EXAMPLES.find((e) => e.id === id)
export const creditLine = ({ credit: c }) => `${c.title} by ${c.by}. ${c.license}. ${c.changes}.`
export const exampleUrl = (id, file) => new URL(`examples/${id}/${file}`, document.baseURI).href
