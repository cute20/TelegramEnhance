import type { Rule, SourceKind, Media, Route } from './models'
import type { HistoryRead, PreparedScan } from './scan'
import { postLink } from './logic.ts'
export interface Form extends Omit<Rule, 'kind'> {
  kind: SourceKind
  from: string
  to: string
}
export interface Picked {
  files: Media[]
  title: string
  source: string
  entry?: string
  partial: boolean
  scanId?: string
}
export interface DraftScan {
  form: Form
  read: HistoryRead
  prepared?: PreparedScan
}
export function initialForm(route: Route, dir: string, dup: Form['dup']): Form {
  const existing = route.edit
  if (route.scan) {
    const { form } = route.scan.snapshot as DraftScan
    return { ...form, main: [...form.main], comments: [...form.comments] }
  }
  return {
    id: existing?.id || '',
    revision: existing?.revision || 0,
    enabled: existing?.enabled ?? false,
    name: existing?.name || '',
    kind: existing?.kind || (route.post ? 'post' : 'channel'),
    source: existing?.source || (route.post ? postLink(route.post) : route.source || ''),
    main: existing?.main.slice() ?? [],
    comments: existing?.comments.slice() ?? ['video'],
    range: existing?.range ?? (route.once ? 'month' : 'new'),
    dir: existing?.dir || dir,
    dup: existing?.dup || dup,
    filter: existing?.filter || '',
    start: existing?.start || '',
    end: existing?.end || '',
    from: '',
    to: '',
  }
}
