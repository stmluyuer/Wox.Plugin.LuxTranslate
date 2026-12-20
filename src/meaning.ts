import type { Edition } from "./notebook"
import type { Labels } from "./ui"

// 数量是版式，不是指引模型把名字当产品代号的线索。仅切末尾明确的乘号计数。
export function itemParts(raw: string) {
  const m = /^([\p{L}][\p{L}\p{M}'’.-]*(?:[ \t]+[\p{L}][\p{L}\p{M}'’.-]*){0,3})([ \t]*[×✕][ \t]*\d{1,8})$/u.exec(raw)
  return m ? { name: m[1], suffix: m[2] } : undefined
}

const turn = /^(?:[^\s:：]{1,18}[:：]\s*|[-–—]\s+|[「『【])/u
// 只有尾部有可能改变已读句子的极性或核心条件，才需要两个读法。
// 不能把换屏快、无标点、句首小写等本身当作合并依据。
export function continuation(previous: string, raw: string) {
  const tail = previous.trim().split(/\r?\n/).pop()?.trim() || ""
  const next = raw.trim()
  if (!tail || tail.length > 360 || next.length > 110 || /[.!?。！？:]$/.test(tail) || turn.test(tail) || turn.test(next) || /[\r\n]/.test(next)) return
  if (/(?:\[\[LX|[<>{}|%\x60\\]|https?:|[a-z]:\/)/i.test(tail + next)) return
  const negative = /\b(?:can(?:not|['’]t)|could(?:\s+not|n['’]t)|never|not|no)\b/i.test(tail)
  const intensifier = negative && /^(?:enough\b|too (?:much|often|highly|soon)\b|any (?:more|less)\b)/i.test(next)
  const qualification = /^(?:unless|except(?:\s+(?:for|when|if))?|only if|provided that|but not)\s+\S/i.test(next)
  if (!intensifier && !qualification) return
  return tail + " " + next
}

export function alternatives(e: Edition, standalone: string, t: Labels) {
  const both = e.alternative
  if (!e.ambiguous) return ""
  return [
    (forceHint(e.references[e.references.length - 1] || "", e.units[0]?.source || "") ? t("若接上句（强调程度）：", "If continued (emphasis): ") : t("若接上句：", "If continued: ")) +
      (both || t("可能改变上句含义，请显式合译", "Meaning may change. Translate both together.")),
    t("若独立说：", "If separate: ") + (e.previousTarget ? e.previousTarget + " —— " : "") + standalone
  ].join("\n")
}
export function identityNotice(raw: string, text: string, from: string, to: string, t: Labels) {
  if (from === to || raw.trim() !== text.trim()) return ""
  // 仅对跨文字系统的普通短语提醒，不把缩写、路径、变量和人名都判为翻译失败。
  const name = itemParts(raw)?.name ?? raw.trim()
  if (!/^(?:zh|ja|ko)$/.test(to) || !/^([A-Za-z][a-z]{2,})(?: [A-Za-z][a-z]+){0,2}$/.test(name)) return ""
  return t("原词未变化 · 可补用途或带参考精译", "Unchanged · Add context or refine")
}

// 只对中英文中唯一且同一周几的明确开区间纠偏。存在复合期限、星期不匹配或其它时点时交给核对提示。
export function strictWeekday(raw: string, translation: string) {
  const dates = Array.from(raw.matchAll(/(本|下|这)?(?:周|星期)([一二三四五六日天])/g))
  if (dates.length !== 1 || !raw.slice(dates[0].index! + dates[0][0].length).startsWith("之前") || /不晚于|截至|最迟|之前或|(?:早|晚)上|下午|中午|\d+[点时:]/.test(raw)) return translation
  const english = Array.from(translation.matchAll(/\b(Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday)\b/gi))
  const day = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "sunday"]["一二三四五六日天".indexOf(dates[0][2])]
  if (english.length !== 1 || english[0][0].toLowerCase() !== day) return translation
  const index = english[0].index!
  const prefix = translation.slice(0, index)
  if (!/\bby\s+(?:(?:next|this)\s+)?$/i.test(prefix)) return translation
  return prefix.replace(/\bby\b(?=\s+(?:(?:next|this)\s+)?$)/i, word => (word === "By" ? "Before" : word === "BY" ? "BEFORE" : "before")) + translation.slice(index)
}

export function forceHint(previous: string, raw: string) {
  return /\b(?:can(?:not|['’]t)|could(?:\s+not|n['’]t)|never)\s+(?:recommend|thank|praise|stress|emphasize|emphasise|appreciate|say)\b/i.test(previous) && /^enough\b/i.test(raw.trim())
}
