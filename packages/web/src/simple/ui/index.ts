// The building blocks of the simple view. Pages import from here only.
export { Ask, type AskProps, type AskResult } from "./ask.ts";
export { Avatar, duoOf, FACE_COLOURS, initialOf, type AvatarProps, type Duo, type FaceColour } from "./avatar.ts";
export { Button, type ButtonProps } from "./button.ts";
export { Choice, Switch, type ChoiceOption, type ChoiceProps, type SwitchProps } from "./choice.ts";
export { Details, type DetailItem, type DetailsProps } from "./details.ts";
export { glyph, type GlyphName } from "./icons.ts";
export { LanguageToggle, SimplePage, type SimplePageLayout } from "./page.ts";
export { Panel, Row, type PanelProps, type RowProps } from "./panel.ts";
export { Sentence, type SentenceProps } from "./sentence.ts";
export { AllDone, Empty, Failed, PageGuard, Waiting } from "./states.ts";
