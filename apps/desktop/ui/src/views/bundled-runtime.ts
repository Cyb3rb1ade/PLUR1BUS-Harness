import { installRuntime } from "./install-runtime.ts";
import { openSheet } from "../components/sheet.ts";
import { element, append } from "../components/dom.ts";
import { button } from "../components/button.ts";
import { initialWizard, advanceWizard, agreeWizard, foundRuntimes, completeWizard, failWizard, retryWizard, wizardError, errors, type Wizard } from "../models/wizard-model.ts";
import type { DesktopTransport } from "../ipc.ts";
import type { MessageKey } from "../i18n.ts";
import { redactedTail } from "../models/redact.ts";
import { isTimeout } from "../models/deadline.ts";
import { enrollmentGrants } from "./enrollment-grants.ts";
import type { EnrollmentGrants } from "../ipc.ts";
// A state the harness can be in reads the tray's word (#740); the rest describe the runtime or an operation.
const stateKeys = new Map<string,MessageKey>([["ready","tray.state.ready"],["stopped","tray.state.down"],["starting","tray.state.starting"],["crashed","tray.state.crashed"],["not-installed","runtime.status.not-installed"],["runtime-down","runtime.status.runtime-down"],["error","runtime.status.error"]]);
export function bundledRuntime(transport:DesktopTransport,t:(key:MessageKey,values?:Record<string,string>)=>string,refresh:()=>void) {
 const renderInstallRuntime=installRuntime(transport,t,refresh,()=>{state={...state,step:"runtime"};void detect();});
 let state:Wizard=initialWizard(), busy=false, status="", log="", memory=3, phase="image";
 let grants:EnrollmentGrants={};
 // The log read has its own state: it must not freeze the runtime controls, and a slow tail must not pass for a harness state.
 let logs:"idle"|"loading"|"failed"|"timeout"="idle";
 void transport.harnessStatus?.().then(value=>{status=value.state;if(value.resources)memory=value.resources.memoryMiB/1024;refresh();}).catch(()=>{});
 void transport.harnessStatusEvents?.(value=>{status=value.state;refresh();}).catch(()=>{});
 async function detect() {if(!transport.runtimeDetect||busy)return;busy=true;refresh();try{const rows=await transport.runtimeDetect();state=foundRuntimes(state,rows,rows.find(r=>r.state==="ready")?.id??rows[0]?.id??null);}catch{state=failWizard(state,"runtime");}finally{busy=false;refresh();}}
 async function install() {if(!transport.bundleInstall||!state.selected||busy)return;const operation=state.operation;busy=true;phase="image";refresh();let unlisten:(()=>void)|undefined;try{try{unlisten=await transport.bundleProgress?.(step=>{if(state.step==="installing"&&state.operation===operation){phase=step;refresh();}});}catch{/* Progress is cosmetic: a listener that cannot register must not strand the install. */}const result=await transport.bundleInstall(state.selected,state.agreed,grants);state=completeWizard(state,result.connectionId,operation);}catch(error){if(state.operation===operation)state=failWizard(state,wizardError(error));}finally{unlisten?.();busy=false;refresh();}}
 function primary() {if(busy)return;state=advanceWizard(state);refresh();if(state.step==="runtime")void detect();if(state.step==="installing")void install();if(state.step==="opened"&&state.connectionId)void transport.openConnection(state.connectionId).catch(()=>{state=failWizard(state,"pairing");refresh();});}
 function wizard():HTMLElement {
  const body=element("section","content bundled-wizard");const h=element("h1",undefined,t(`wizard.${state.step}` as MessageKey));h.tabIndex=-1;append(body,h);
  const steps=element("ol","wizard-steps");for(const step of ["welcome","licences","runtime","install-runtime","installing","done"]){const row=element("li",undefined,t(`wizard.${step}` as MessageKey));if(step===state.step)row.setAttribute("aria-current","step");steps.append(row);}const rail=element("aside","wizard-rail");rail.append(steps);body.append(rail);const stepsButton=button(t("wizard.steps"),()=>openSheet(t("wizard.steps"),steps.cloneNode(true) as HTMLElement,t("panel.close"),()=>stepsButton.focus()));stepsButton.classList.add("wizard-steps-button");body.append(stepsButton);
  if(state.step==="welcome")body.append(element("p",undefined,t("wizard.welcomeBody")));
  if(state.step==="licences") {append(body,element("p",undefined,t("wizard.licencesBody")),element("p",undefined,t("wizard.licenceNotices")));const label=element("label","quit-choice"),input=document.createElement("input");input.type="checkbox";input.checked=state.agreed;input.addEventListener("change",()=>{state=agreeWizard(state,input.checked);refresh();});append(label,input,element("span",undefined,t("wizard.agree")));body.append(label);}
  if(state.step==="runtime") {const group=element("fieldset","runtime-choices");group.append(element("legend",undefined,t("wizard.chooseRuntime")));for(const runtime of state.runtimes){const label=element("label","quit-choice"),input=document.createElement("input");input.type="radio";input.name="runtime";input.checked=state.selected===runtime.id;input.disabled=!["ready","stopped"].includes(runtime.state);input.addEventListener("change",()=>{state={...state,selected:runtime.id};});append(label,input,element("span",undefined,`${runtime.engine} ${runtime.version} — ${runtime.endpoint}`));group.append(label);}body.append(group,enrollmentGrants(grants,t));}
  if(state.step==="install-runtime")append(body,renderInstallRuntime(),element("p",undefined,t("wizard.runtimeGuide")),button(t("runtime.recheck"),()=>{state={...state,step:"runtime"};void detect();}));
  if(state.step==="installing") {const progress=element("p",undefined,t("wizard.installingBody"));progress.setAttribute("role","status");body.append(progress);const phases=element("ol","install-phases");for(const item of ["copy","checksums","unpack","volumes","start","health"]){const key=item==="checksums"&&phase==="image"?"verify":item;const row=element("li",undefined,t(`wizard.progress.${key}` as MessageKey));if((phase==="image"&&item==="copy")||(phase==="volumes"&&item==="volumes")||(phase==="start"&&item==="start")||(["owner","pairing"].includes(phase)&&item==="health"))row.setAttribute("aria-current","step");phases.append(row);}body.append(phases);const cancel=button(t("wizard.cancel"),()=>{const selected=state.selected;if(selected)void transport.bundleCancel?.(selected).then(()=>{if(state.step==="installing"){state=failWizard(state,"cancelled");refresh();}}).catch(()=>{});});body.append(cancel);}
  if(state.step==="error") {const alert=element("p",undefined,t(errors[state.error??"runtime"].message));alert.setAttribute("role","alert");append(body,alert,button(t("wizard.retry"),()=>{state=retryWizard(state);void detect();}));}
  if(!["error","installing","install-runtime","opened"].includes(state.step)){const next=button(t(state.step==="done"?"wizard.open":"wizard.continue"),primary,"primary");next.disabled=busy||(state.step==="licences"&&!state.agreed);body.append(next);}const choices=element("aside","wizard-choices");append(choices,element("h2",undefined,t("wizard.choices")),element("p",undefined,state.runtimes.find(r=>r.id===state.selected)?.engine??t("runtime.status.unknown")));body.append(choices);return body;
 }
 async function action(fn:()=>Promise<unknown>){if(busy)return;busy=true;refresh();try{await fn();status=(await transport.harnessStatus?.())?.state??"";}catch{status="error";}finally{busy=false;refresh();}}
 async function loadLogs(){if(logs==="loading")return;logs="loading";refresh();try{log=await transport.harnessLogsTail?.()??"";logs="idle";}catch(error){logs=isTimeout(error)?"timeout":"failed";}finally{refresh();}}
 function settings():HTMLElement {
  const body=element("section","settings-card runtime-settings");append(body,element("h2",undefined,t("nav.runtime")),element("p",undefined,t("runtime.nativeOnly")));
  const stateText=element("p",undefined,t(stateKeys.get(status)??"runtime.status.unknown"));stateText.setAttribute("role","status");body.append(stateText);
  const recheck=button(t("runtime.recheck"),()=>{void detect();void transport.harnessStatus?.().then(value=>{status=value.state;refresh();});});recheck.disabled=busy;body.append(recheck);
  for(const row of state.runtimes)body.append(element("p","runtime-endpoint",`${row.engine} ${row.version} — ${row.endpoint}`));
  const label=element("label","memory-control"),input=document.createElement("input");input.type="range";input.min="2";input.max="16";input.step="1";input.value=String(memory);input.setAttribute("aria-label",t("runtime.memory"));const output=element("output",undefined,t("runtime.memoryValue",{gib:String(memory)}));input.addEventListener("input",()=>{memory=Number(input.value);output.textContent=t("runtime.memoryValue",{gib:String(memory)});});append(label,element("span",undefined,t("runtime.memory")),input,output);body.append(label);
  const apply=button(t("runtime.applyMemory"),()=>void action(()=>transport.harnessStart?.(memory)??Promise.reject()));apply.disabled=busy;body.append(apply);
  for(const [key,fn] of [["runtime.start",()=>transport.harnessStart?.()],["runtime.stop",()=>transport.harnessStop?.()]] as const){const control=button(t(key),()=>void action(()=>fn()??Promise.reject()));control.disabled=busy;body.append(control);}
  const retry=logs==="failed"||logs==="timeout";const showLogs=button(t(retry?"runtime.logsRetry":"runtime.logs"),()=>void loadLogs());showLogs.disabled=logs==="loading";body.append(showLogs);
  if(logs==="loading"){const wait=element("p",undefined,t("runtime.logsLoading"));wait.setAttribute("role","status");body.append(wait);}
  if(retry){const error=element("p",undefined,t(logs==="timeout"?"runtime.logsTimeout":"runtime.logsFailed"));error.setAttribute("role","alert");body.append(error);}
  if(log)body.append(element("pre","runtime-log",redactedTail(log)));
  return body;
 }
 return {wizard,settings,reset:()=>{state=initialWizard();grants={};refresh();},detect};
}
