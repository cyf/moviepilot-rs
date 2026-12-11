const tmdb = 'https://image.tmdb.org/t/p/'

export const titles = [
  {
    id: 'dune',
    title: 'Dune: Part Two',
    chinese: '沙丘2',
    year: 2024,
    kind: 'movies',
    poster: '1pdfLvkbY9ohJlCjQH2CZjjYVvJ.jpg',
  },
  {
    id: 'interstellar',
    title: 'Interstellar',
    chinese: '星际穿越',
    year: 2014,
    kind: 'movies',
    poster: 'gEU2QniE6E77NI6lCU6MxlNBvIx.jpg',
  },
  {
    id: 'oppenheimer',
    title: 'Oppenheimer',
    chinese: '奥本海默',
    year: 2023,
    kind: 'movies',
    poster: 'ptpr0kGAckfQkJeJIt8st5dglvd.jpg',
  },
  {
    id: 'severance',
    title: 'Severance',
    chinese: '人生切割术',
    year: 2022,
    kind: 'tv',
    poster: 'pPHpeI2X1qEd1CS1SeyrdhZ4qnT.jpg',
  },
  {
    id: 'batman',
    title: 'The Batman',
    chinese: '新蝙蝠侠',
    year: 2022,
    kind: 'movies',
    poster: '74xTEgt7R36Fpooo50r9T25onhq.jpg',
  },
  {
    id: 'arcane',
    title: 'Arcane',
    chinese: '英雄联盟：双城之战',
    year: 2021,
    kind: 'tv',
    poster: 'fqldf2t8ztc9aiwn3k6mlX3tvRT.jpg',
  },
] as const

export type Title = (typeof titles)[number]
export const featuredTitle = titles[0]
export const backdrop = `${tmdb}w1280/8b8R8l88Qje9dn9OE8PY05Nxl1X.jpg`
export const posterUrl = (title: Title) => `${tmdb}w342/${title.poster}`

export type DownloadRow = {
  id: Title['id']
  format: string
  progress: number
  state: 'downloading' | 'paused' | 'complete'
  speed?: string
  added: string
}

export const sampleDownloads: readonly DownloadRow[] = [
  {
    id: 'dune',
    format: '2160p · WEB-DL',
    progress: 72,
    state: 'downloading',
    speed: '18.4 MB/s',
    added: '2026-10-21T02:00:00Z',
  },
  {
    id: 'severance',
    format: '1080p · S02',
    progress: 41,
    state: 'downloading',
    speed: '6.8 MB/s',
    added: '2026-10-21T01:45:00Z',
  },
  { id: 'arcane', format: '1080p · S02', progress: 28, state: 'paused', added: '2026-10-20T07:25:00Z' },
  { id: 'interstellar', format: '2160p · BluRay', progress: 100, state: 'complete', added: '2026-10-19T13:50:00Z' },
]
