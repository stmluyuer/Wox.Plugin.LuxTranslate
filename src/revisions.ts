import type { Edition, Entry, Unit } from "./notebook"
import { uid } from "./notebook"

// 段号只是视图位置。首次编辑才给片段分配身份；合译继承所覆盖的所有位置，
// 另发一次整篇翻译则没有可证明的对应关系，不能在两份分段间猜测替换。
export function revision(u: Unit) {
  return (u.rev ??= uid())
}
export const anchors = (u: Unit) => u.slots || [revision(u)]
export const sameIds = (a: string[], b: string[]) => a.length === b.length && a.every((id, i) => id === b[i])

export function locate(units: Unit[], keys: string[]) {
  const start = units.findIndex(u => (u.slots?.[0] ?? u.rev) === keys[0])
  if (start < 0) return
  const span: Unit[] = []
  let offset = 0
  for (let i = start; i < units.length; i++) {
    const ids = anchors(units[i])
    if (!ids.every((id, j) => keys[offset + j] === id)) return
    offset += ids.length
    span.push(units[i])
    if (offset === keys.length) return { start, span }
  }
  return undefined
}

// 每次只在当前版本上拼接。原候选仍是只读对照，不让先完成的另一段被旧快照覆盖。
function splice(active: Edition, start: number, count: number, replacements: Unit[], title: string): Edition {
  const units = [...active.units.slice(0, start), ...replacements, ...active.units.slice(start + count)]
  return { ...active, title, units, range: undefined, appliedSection: undefined, alternative: undefined, ambiguous: undefined, previousTarget: undefined, unchanged: false }
}

export function placement(active: Edition, candidate: Edition) {
  const index = candidate.range ?? candidate.appliedSection
  const unit = index === undefined ? undefined : candidate.units[index]
  if (!unit?.slots || !unit.parents) return
  const at = locate(active.units, unit.slots)
  if (!at) return
  const ids = at.span.map(revision)
  const applied = ids.length === 1 && ids[0] === unit.rev
  const conflict = !applied && !sameIds(ids, unit.parents)
  return {
    ...at,
    ids,
    applied,
    conflict,
    apply() {
      const replacement = conflict ? { ...unit, parents: ids, rev: uid() } : unit
      return { ...splice(active, at.start, ids.length, [replacement], candidate.title), appliedSection: at.start }
    }
  }
}

export function priorSection(d: Entry, index: number) {
  const active = d.editions[d.active]
  const unit = active.units[index]
  if (!unit?.slots || !unit.parents) return
  for (const previous of d.prior.slice().reverse()) {
    const at = locate(d.editions[previous].units, unit.slots)
    if (!at || !sameIds(at.span.map(revision), unit.parents)) continue
    return (title: string) => splice(active, index, 1, at.span, title)
  }
  return undefined
}

// 首译、当前和八步撤回链不可淘汰。按对象定位候选，不能拿曾经的数组下标提交。
export function addVersion(d: Entry, edition: Edition, base?: Edition) {
  if (d.editions.length >= 24) {
    const keep = new Set([0, d.active, ...d.prior])
    const drop = d.editions.findIndex((item, i) => !keep.has(i) && item !== base)
    if (drop >= 0) {
      d.editions.splice(drop, 1)
      if (d.active > drop) d.active--
      d.prior = d.prior.map(index => (index > drop ? index - 1 : index))
    }
  }
  return d.editions.push(edition) - 1
}
