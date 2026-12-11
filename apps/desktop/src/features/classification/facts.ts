import type { MediaFacts } from '@/shared/api/generated'
export const emptyFacts = (): MediaFacts => ({
  countries: null,
  genre_keys: null,
  genre_names: null,
  adult: null,
  runtime: null,
  content_rating: null,
  companies: null,
  networks: null,
})
export const fieldKey = (field: string) => `classificationField_${field.replaceAll('.', '_')}`
export const splitValues = (text: string) =>
  text
    .split(/[,，\n]/)
    .map((value) => value.trim())
    .filter(Boolean)
