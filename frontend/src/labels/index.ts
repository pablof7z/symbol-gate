/**
 * Labels: inline annotations on real symbols.
 *
 * {@link LabelList} is safe anywhere a symbol is rendered — a tree row, the
 * inspector — and never introduces structure. {@link LabelEditor} is the
 * inspector's optional editing control, and renders nothing at all when the
 * session cannot edit labels.
 */

export { LABEL_EDIT_SIGNING_NOTICE, LabelEditor, defaultLabelEditorApi, describeLabelFailure } from "./LabelEditor";
export type { LabelEditorApi, LabelEditorProps } from "./LabelEditor";
export { LabelList } from "./LabelList";
export type { LabelListProps } from "./LabelList";
