import { structure } from '../structure'

export const isCaptionText = (text: string): boolean => structure('tree.caption', text)
