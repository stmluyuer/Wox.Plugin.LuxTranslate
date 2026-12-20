type SourceUnit = { source: string; before: string; fixed?: boolean }

// 只认明确的警示、限定和否定指令。普通对白中的 if、但、however 本身不是限制。
const cues = [
  /(?:^|[\n。.!?;:,、])[\s#*_>※⚠️【「\[(-]*(?:warning|caution|danger|exceptions?|警告|注意|危険|危险|危險|例外)(?=$|[:!。.\n\]】」)*]| +[-—])|⚠/gi,
  /\b(?:unless|except|only\s+(?:if|when)|not\s+until|must\s+not|mustn't)\b|除非|仅当|僅當|只有(?=.{1,40}才)|否则|否則|但し|ただし(?!い)|を除き/gi,
  /(?:^|[\n.!?;:,])\s*(?:please\s+)?do\s+not\b|\b(?:however|but)[,\s]+(?:do\s+not|don't|never)\b|(?:但(?:是)?|不过|不過)[,、\s]*(?:不要|不能|不可|不得|并非|並非)|请勿|請勿|切勿|严禁|嚴禁|禁止/gi
]

const consequence =
  /\b(?:irreversible|(?:cannot|can't|can not)\s+be\s+(?:undone|reversed|recovered)|(?:also|permanently)\s+delete[sd]?)\b|不可逆|无法(?:撤销|恢复)|無法(?:撤銷|恢復)|永久(?:删除|刪除)|除外|場合(?:のみ|に限り)|を除く|(?:元に戻|取り消)せ(?:ない|ません)|てはいけ(?:ない|ません)/i

export function qualifierEnd(units: readonly SourceUnit[]): number {
  let next = -1
  for (let i = units.length - 1; i >= 0; i--) {
    const unit = units[i]
    if (unit.fixed && !unit.source.includes("⚠")) continue
    const text = unit.source.trim().normalize("NFKC").replace(/’/g, "'")
    if (!text) continue
    let found = false
    for (const cue of cues) {
      for (const match of text.matchAll(cue)) {
        // 独立的「Warning:」或结尾的「ただし、」还没有说出限制，等到下一块正文。
        if (next >= 0 && !/[\p{L}\p{N}]/u.test(text.slice(match.index! + match[0].length))) return next
        found = true
      }
    }
    if (found || consequence.test(text)) return i
    next = i
  }
  return -1
}

export function waitingOnQualifier(units: readonly (SourceUnit & { pending?: boolean })[]): boolean {
  const end = qualifierEnd(units)
  return end >= 0 && units.some((unit, i) => i <= end && unit.pending)
}
