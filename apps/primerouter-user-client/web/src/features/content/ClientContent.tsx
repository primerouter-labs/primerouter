import type {ClientContentDocument,ClientNotice} from "../../shared/api/types";
import {useEffect,useState} from "react";
import {useTranslation} from "react-i18next";
import {ExternalLink,Globe,BookOpen,Info,ChevronDown,ChevronUp,X} from "lucide-react";
import githubMark from "../../assets/brand/github.svg";
import {getClientContent,getClientNotices} from "../../shared/api/client";
import {CLIENT_CONTENT_LINK_ID} from "../../shared/constants/domain";
export function ClientResources({variant="resources",onNavigate}:{variant?:"resources"|"menu"|"login";onNavigate?:()=>void}={}){
 const {t,i18n}=useTranslation("content");const [content,setContent]=useState<ClientContentDocument|null>(null);
 useEffect(()=>{let alive=true;const load=()=>{if(document.visibilityState==="hidden")return;void getClientContent().then(value=>{if(alive)setContent(value);}).catch(cause=>{console.error("Failed to load client content",cause);});};load();const timer=setInterval(load,30000);return()=>{alive=false;clearInterval(timer);};},[]);
 const links=(content?.links??[]).flatMap(link=>{
  if(!link.enabled)return [];
  try{
   const parsed=new URL(link.url);
   return [{link,github:parsed.hostname==="github.com"}];
  }catch(cause){
   console.error("Ignoring invalid client content link URL",link.url,cause);
   return [];
  }
 });
 if(!links.length&&variant!=="login")return null;
 const language=(i18n.resolvedLanguage??"en").split("-")[0];
 const Container=variant==="menu"?"div":"nav";
 return <Container className={variant==="menu"?"space-y-1":variant==="login"?"flex flex-wrap items-center justify-center gap-x-5 gap-y-2":"my-2 grid gap-0.5 border-t pt-2"} data-client-resources>
 {variant==="login"?<a href="https://primerouter.com/" target="_blank" rel="noreferrer" onClick={onNavigate} className="group inline-flex min-h-9 items-center gap-2 rounded-md px-2.5 py-2 text-sm font-medium text-muted-foreground outline-none transition-colors hover:bg-muted hover:text-primary focus-visible:ring-2 focus-visible:ring-ring"><Globe aria-hidden="true" className="size-[18px] shrink-0 opacity-65 transition-opacity group-hover:opacity-100"/><span>{t("website")}</span><ExternalLink aria-hidden="true" className="size-3.5 shrink-0 opacity-50 transition-opacity group-hover:opacity-100"/></a>:null}
 {links.map(({link,github})=>{
  const label=link.labels[language]??link.labels.en??link.labels.zh??Object.values(link.labels)[0];
  const Icon=link.id===CLIENT_CONTENT_LINK_ID.DOCS?BookOpen:ExternalLink;
  return <a key={link.id} href={link.url} target="_blank" rel="noreferrer" onClick={onNavigate} className={variant==="menu"?"flex min-h-9 w-full items-center gap-2 rounded-md px-3 py-2 text-left text-sm font-medium text-muted-foreground outline-none transition-colors hover:bg-accent hover:text-accent-foreground focus-visible:ring-[3px] focus-visible:ring-ring/40":variant==="login"?"group inline-flex min-h-9 items-center gap-2 rounded-md px-2.5 py-2 text-sm font-medium text-muted-foreground outline-none transition-colors hover:bg-muted hover:text-primary focus-visible:ring-2 focus-visible:ring-ring":"flex min-h-8 items-center gap-2 rounded-md px-2 text-xs text-muted-foreground hover:bg-muted hover:text-foreground"}>{github?<img src={githubMark} alt="" aria-hidden="true" width={variant==="login"?18:16} height={variant==="login"?18:16} className={variant==="login"?"size-[18px] shrink-0 opacity-65 transition-opacity group-hover:opacity-100 dark:invert":"size-4 shrink-0 dark:invert"}/>:<Icon className={variant==="menu"?"size-4 shrink-0":"size-3.5 shrink-0"}/>}<span className="min-w-0 break-words">{label}</span>{variant==="login"?<ExternalLink aria-hidden="true" className="size-3.5 shrink-0 opacity-50 transition-opacity group-hover:opacity-100"/>:null}</a>;
 })}</Container>;
}
export function ClientAnnouncements({owner}:{owner:string}){
 const {t,i18n}=useTranslation("content");const [items,setItems]=useState<ClientNotice[]>([]);const [closed,setClosed]=useState<string[]>([]);const [expanded,setExpanded]=useState(false);
 const language=(i18n.resolvedLanguage??"en").split("-")[0];
 const key=(notice:ClientNotice)=>JSON.stringify(["primerouter-notice",owner,notice.id,notice.updatedAt]);
 useEffect(()=>{let alive=true;setItems([]);setExpanded(false);const load=()=>{if(document.visibilityState==="hidden")return;void getClientNotices(language).then(values=>{if(alive)setItems(values);}).catch(cause=>{console.error("Failed to load client announcements",cause);});};load();const timer=setInterval(load,30000);return()=>{alive=false;clearInterval(timer);};},[owner,language]);
 const visible=items.find(notice=>{const id=key(notice);let dismissed=false;try{dismissed=localStorage.getItem(id)==="1";}catch{}return !closed.includes(id)&&!dismissed&&(!notice.startsAt||new Date(notice.startsAt).getTime()<=Date.now())&&(!notice.endsAt||new Date(notice.endsAt).getTime()>Date.now());});
 if(!visible)return null;
 return <section className="mb-3 min-w-0 rounded-md border bg-muted/20" data-client-announcement>
  <div className="flex items-start gap-2 px-3 py-2"><Info className="mt-0.5 size-4 shrink-0 text-muted-foreground"/><button type="button" aria-expanded={expanded} className="flex min-w-0 flex-1 items-start gap-2 text-left text-xs font-medium" onClick={()=>setExpanded(value=>!value)}><span className="min-w-0 flex-1 break-words">{visible.title}</span>{expanded?<ChevronUp className="size-3.5 shrink-0"/>:<ChevronDown className="size-3.5 shrink-0"/>}</button><button type="button" title={t("dismiss")} aria-label={t("dismiss")} className="inline-flex size-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground hover:text-foreground" onClick={()=>{const id=key(visible);try{localStorage.setItem(id,"1");}catch{}setClosed(values=>[...values,id]);setExpanded(false);}}><X className="size-3.5"/></button></div>
  {expanded?<p className="max-h-64 overflow-y-auto whitespace-pre-wrap break-words border-t px-3 py-3 text-xs leading-5">{visible.content}</p>:null}
 </section>;
}
