import { Badge, Button } from '@fluentui/react-components'
import { MoviesAndTvRegular, StarFilled } from '@fluentui/react-icons'
import { useState } from 'react'
import type { Media } from '@/shared/api/generated'
import './media-grid.css'

function Poster({ url }: { url?: string | null }) {
  const [failed, setFailed] = useState(false)
  return url && !failed ? (
    <img src={url} alt="" loading="lazy" onError={() => setFailed(true)} />
  ) : (
    <MoviesAndTvRegular />
  )
}

export function MediaGrid({
  items,
  movies,
  television,
  select,
}: {
  items: readonly Media[]
  movies: string
  television: string
  select: (media: Media) => void
}) {
  return (
    <div className="media-grid fluent-media-grid">
      {items.map((media) => (
        <Button
          key={`${media.provider ?? 'tmdb'}:${media.kind}:${media.id}`}
          type="button"
          appearance="transparent"
          className="media-card"
          onClick={() => select(media)}
        >
          <span className="poster">
            <Poster key={media.poster} url={media.poster} />
            {media.rating > 0 && (
              <Badge appearance="filled" color="important" className="media-rating" icon={<StarFilled />}>
                {media.rating.toFixed(1)}
              </Badge>
            )}
          </span>
          <strong>{media.title}</strong>
          <span className="media-description">
            {[media.year, media.kind === 'tv' ? television : movies].filter(Boolean).join(' · ')}
          </span>
        </Button>
      ))}
    </div>
  )
}
