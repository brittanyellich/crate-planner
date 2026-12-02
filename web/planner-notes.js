function plannerDocumentUrl(value) {
 try {
  const url=new URL(value);
  return ['http:','https:'].includes(url.protocol)&&!url.username&&!url.password?url.href:null;
 } catch { return null; }
}

const plannerMarkdown=window.markdownit({html:false}).disable('image');
plannerMarkdown.validateLink=value=>Boolean(plannerDocumentUrl(value));
plannerMarkdown.renderer.rules.link_open=(tokens,index,options,env,self)=>{
 tokens[index].attrSet('target','_blank');
 tokens[index].attrSet('rel','noopener noreferrer');
 return self.renderToken(tokens,index,options);
};

function plannerNoteMarkup(target,source) {
 target.innerHTML=plannerMarkdown.render(source);
}

function plannerNoteFields(record,notes,documentUrl) {
 const updated={...record};
 if(notes.trim())updated.notes=notes;
 else delete updated.notes;
 if(documentUrl)updated.documentUrl=documentUrl;
 else delete updated.documentUrl;
 return updated;
}

function openPlannerNotes({title,record,save}) {
 const dialog=document.createElement('dialog');
 dialog.className='planner-note-dialog';
 dialog.setAttribute('aria-label','Notes for '+title);
 dialog.innerHTML=`
  <form class="planner-note-form">
   <header><h2></h2><button type="button" class="planner-note-close" aria-label="Close notes">×</button></header>
   <label>Markdown notes <textarea rows="9" maxlength="8192" placeholder="Add prep, decisions, or follow-up notes" autofocus></textarea></label>
   <section aria-label="Markdown preview">
    <h3>Preview</h3><div class="planner-note-preview"></div>
   </section>
   <label>Document link <input type="url" maxlength="2048" placeholder="https://"></label>
   <a class="planner-note-document" target="_blank" rel="noopener noreferrer" hidden>Open document</a>
   <p role="status"></p>
   <footer><button type="submit">Save notes</button></footer>
  </form>`;
 const form=dialog.querySelector('form');
 const textarea=form.querySelector('textarea');
 const input=form.querySelector('input');
 const preview=form.querySelector('.planner-note-preview');
 const link=form.querySelector('a');
 const status=form.querySelector('[role=status]');
 const submit=form.querySelector('[type=submit]');
 const close=form.querySelector('.planner-note-close');
 form.querySelector('h2').textContent=title;
 textarea.value=typeof record.notes==='string'?record.notes:'';
 input.value=typeof record.documentUrl==='string'?record.documentUrl:'';
 const render=()=>{
  plannerNoteMarkup(preview,textarea.value);
  if(!textarea.value.trim())preview.textContent='Your Markdown preview appears here.';
 };
 const updateLink=()=>{
  const url=plannerDocumentUrl(input.value.trim());
  link.hidden=!url;
  if(url)link.href=url;
  else link.removeAttribute('href');
 };
 textarea.oninput=render;
 input.oninput=updateLink;
 close.onclick=()=>dialog.close();
 dialog.addEventListener('close',()=>dialog.remove(),{once:true});
 dialog.addEventListener('cancel',event=>{if(submit.disabled)event.preventDefault();});
 form.onsubmit=async event=>{
  event.preventDefault();
  const entered=input.value.trim();
  const url=entered?plannerDocumentUrl(entered):null;
  if(entered&&!url){status.textContent='Enter a valid HTTP or HTTPS document link.';return;}
  submit.disabled=close.disabled=true;
  status.textContent='Saving…';
  try{
   if(await save(plannerNoteFields(record,textarea.value,url))===false){
    status.textContent='Could not save these notes. Your draft is still open.';
   }else dialog.close();
  }catch(error){status.textContent=error.message;}
  finally{submit.disabled=close.disabled=false;}
 };
 render();updateLink();
 document.body.append(dialog);
 dialog.showModal();
}
