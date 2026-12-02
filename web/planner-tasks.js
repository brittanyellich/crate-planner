function plannerTaskKey() {
 const alphabet='234567abcdefghijklmnopqrstuvwxyz';
 return '3'+Array.from(crypto.getRandomValues(new Uint8Array(12)),byte=>alphabet[byte&31]).join('');
}
function plannerTaskMenu(title) {
 const menu=document.createElement('details');
 menu.className='planner-task-menu';
 const toggle=document.createElement('summary');
 toggle.textContent='⋯';
 toggle.setAttribute('aria-label','Actions for '+title);
 const panel=document.createElement('div');
 panel.className='planner-task-menu-panel';
 menu.append(toggle,panel);
 menu.addEventListener('toggle',()=>{
  if(!menu.open)return;
  for(const other of document.querySelectorAll('.planner-task-menu[open]')){
   if(other!==menu)other.open=false;
  }
  const bounds=toggle.getBoundingClientRect();
  const above=bounds.top-12;
  const below=document.documentElement.clientHeight-bounds.bottom-12;
  menu.dataset.placement=panel.scrollHeight>below&&above>below?'above':'below';
  panel.style.setProperty('--task-menu-height',Math.max(0,menu.dataset.placement==='above'?above:below)+'px');
  panel.style.removeProperty('--task-menu-shift');
  const edges=panel.getBoundingClientRect();
  const shift=Math.max(0,8-edges.left)-Math.max(0,edges.right-document.documentElement.clientWidth+8);
  panel.style.setProperty('--task-menu-shift',shift+'px');
 });
 menu.addEventListener('keydown',event=>{
  if(event.key==='Escape'&&menu.open){
   event.preventDefault();
   event.stopPropagation();
   menu.open=false;
   toggle.focus();
  }
 });
 return {menu,toggle,panel};
}
document.addEventListener('pointerdown',event=>{
 for(const menu of document.querySelectorAll('.planner-task-menu[open]')){
  if(!menu.contains(event.target))menu.open=false;
 }
});
function plannerChecklist(task, update, {label: name = 'Subtasks', compact = false} = {}) {
 const details=document.createElement('details');
 details.className='task-checklist';
 const summary=document.createElement('summary');
 const steps=task.checklist||[];
 const done=steps.filter(step=>step.done).length;
 summary.textContent=steps.length?(compact?done+' of '+steps.length+' steps':name+' · '+done+'/'+steps.length):name;
 details.append(summary);
 steps.forEach((step,index)=>{
  const label=document.createElement('label');
  const check=document.createElement('input');
  check.type='checkbox';check.checked=step.done;
  check.onchange=()=>{const done=check.checked;check.checked=step.done;update({...task,checklist:steps.map((entry,i)=>i===index?{...entry,done}:entry)});};
  label.append(check,' ',step.title);details.append(label);
 });
 const form=document.createElement('form'), input=document.createElement('input'), button=document.createElement('button');
 input.required=true;input.maxLength=256;input.placeholder=compact?'New step':'New subtask';input.setAttribute('aria-label',input.placeholder+' for '+task.title);
 button.textContent=compact?'Add step':'Add subtask';form.append(input,button);details.append(form);
 form.onsubmit=event=>{
  event.preventDefault();const title=input.value.trim();
  if(title)update({...task,checklist:[...steps,{title,done:false}]});
 };
 return details;
}
function plannerWinStar(task, update) {
 const star=document.createElement('button');
 star.type='button';star.className='win-star';
 star.textContent=task.win?'★':'☆';
 star.setAttribute('aria-label','Mark '+task.title+' as a win');
 star.setAttribute('aria-pressed',String(Boolean(task.win)));
 star.onclick=()=>update({...task,win:!task.win});
 return star;
}
function plannerComplete(task, done, completedAt) {
 const record={...task,status:done?'done':'open'};
 if(done)record.doneAt=completedAt;
 else delete record.doneAt;
 return record;
}
