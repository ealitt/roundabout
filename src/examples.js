// Real scans that come with the app, each under an open license: photos, a video, and a LiDAR
// recording. `kind` says which. The files are in
// public/examples/<id>/ and load only when someone picks one. Credits: public/examples/CREDITS.md.
const CC_BY = { license: 'CC BY 4.0', licenseUrl: 'https://creativecommons.org/licenses/by/4.0/' }
const CC_BY_SA = { license: 'CC BY-SA 4.0', licenseUrl: 'https://creativecommons.org/licenses/by-sa/4.0/' }
const MIT = (source) => ({ license: 'MIT', licenseUrl: `${source}/blob/HEAD/LICENSE` })
const numbered = (n) => Array.from({ length: n }, (_, i) => `${String(i + 1).padStart(3, '0')}.jpg`)

export const EXAMPLES = [
  {
    id: 'hound',
    name: 'Stone hound',
    about: '65 phone photos, walking around it',
    kind: 'photos',
    files: numbered(65),
    megabytes: 20,
    size: null,
    credit: {
      title: 'Ascott Hound',
      by: 'Daniel Pett',
      source: 'https://github.com/portableant/ascottHouseHound',
      ...CC_BY,
      changes: '65 of the 121 photos, made smaller, with number plates blurred',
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
  {
    id: 'pot',
    name: 'Clay pot',
    about: '81 photos of a small pot on a printed scale',
    kind: 'photos',
    files: numbered(81),
    megabytes: 24,
    size: null,
    credit: {
      title: 'dataset_flowerpot',
      by: 'Natowi',
      source: 'https://github.com/natowi/dataset_flowerpot',
      ...CC_BY_SA,
      changes: 'Photos made smaller',
    },
  },
  {
    id: 'skull',
    name: 'Model skull',
    about: '72 photos on a turntable. None look down: try Cut out the object to get the top',
    kind: 'photos',
    files: numbered(72),
    megabytes: 10,
    size: null,
    credit: {
      title: 'Photogrammetry Test Set: Skull - Turntable - Strong Lights - White Background - Dotted',
      by: 'alansartlog',
      source: 'https://github.com/AlansCodeLog/photogrammetry-test-sets',
      ...CC_BY,
      changes: 'Photos made smaller',
    },
  },
  {
    id: 'drone',
    name: 'Red drone',
    about: 'A 40 second phone video, two rounds. Thin arms, so a hard one',
    kind: 'video',
    files: ['drone.mp4'],
    megabytes: 11,
    size: null,
    credit: {
      title: 'Drone.mp4 in From-video-to-3D-object',
      by: 'Y Patterns (YaadR)',
      source: 'https://github.com/YaadR/From-video-to-3D-object',
      ...MIT('https://github.com/YaadR/From-video-to-3D-object'),
      changes: 'Saved again without its sound',
    },
  },
  {
    id: 'chair',
    name: 'Garden chair',
    about: 'An iPhone LiDAR scan from the front, 70 depth pictures and 24 photos',
    kind: 'lidar',
    files: ['chair.zip'],
    megabytes: 14,
    size: 'The size comes from LiDAR.',
    credit: {
      title: 'chair_scan in 3dScannerApp_samples',
      by: 'Laan Labs',
      source: 'https://github.com/laanlabs/3dScannerApp_samples',
      ...MIT('https://github.com/laanlabs/3dScannerApp_samples'),
      changes: 'Photos made smaller, and the place it was scanned at removed',
    },
  },
]

export const getExample = (id) => EXAMPLES.find((e) => e.id === id)
export const creditLine = ({ credit: c }) => `${c.title} by ${c.by}. ${c.license}. ${c.changes}.`
export const exampleUrl = (id, file) => new URL(`examples/${id}/${file}`, document.baseURI).href
