function plannerCalendarLink(item, label) {
 try{
  const url=new URL(item.link);
  if(!['http:','https:'].includes(url.protocol)||url.username||url.password)return null;
  const link=document.createElement('a');
  link.textContent=label;link.href=url.href;link.target='_blank';link.rel='noopener noreferrer';
  link.setAttribute('aria-label',label+' '+(item.title||item.label));
  return link;
 }catch{return null;}
}

function renderPlannerCalendar(container, plan, calendarEvents, { agenda = false, showProgress = false, showLinks = true, onProgress, onNotes, remove } = {}) {
 const groups=[[calendarEvents,'Calendar event','events'],[plan?.scheduleItems,'Schedule item','scheduleItems'],[plan?.timeBlocks,'Focus block','timeBlocks']];
 const time=new Intl.DateTimeFormat(undefined,{hour:'numeric',minute:'2-digit'});
 const entries=groups.flatMap(([items,kind,field])=>(items||[]).map((item,index)=>({...item,kind,field,index,startAt:new Date(item.start),endAt:new Date(item.end)})))
  .filter(item=>Number.isFinite(+item.startAt)&&Number.isFinite(+item.endAt)).sort((a,b)=>a.startAt-b.startAt);
 const text=(tag,value)=>Object.assign(document.createElement(tag),{textContent:value});
 container.replaceChildren();
 if(!entries.length){container.append(text('div','Nothing scheduled for this day.'));onProgress?.([],null);return;}
 if(agenda){
 const agendaList=document.createElement('ol');agendaList.className='planner-agenda';
 const timeline=[];
 for(const item of entries){
  const row=text('li',''), title=item.title||item.label;
  row.className='agenda-row';
  const clock=text('time',time.format(item.startAt));
  clock.dateTime=item.start;
  const card=text('article','');card.className='agenda-event';card.dataset.kind=item.field;
  const body=text('div','');body.append(text('strong',title),text('small',time.format(item.startAt)+' – '+time.format(item.endAt)+' · '+item.kind));
  if(showProgress){
   const status=text('span','');
   status.className='agenda-status';
   status.hidden=true;
   body.prepend(status);
   timeline.push({item,card,status});
  }
  if(item.description)body.append(text('small',item.description));
  const join=showLinks&&plannerCalendarLink(item,'Join');
  if(join)body.append(join);
  if(onNotes&&item.field==='events'){
   const notes=text('button','Notes');notes.type='button';notes.className='button planner-note-button';
   notes.setAttribute('aria-label','Notes for '+title);notes.onclick=()=>onNotes(item);body.append(notes);
  }
  card.append(body);
  if(remove){
   const control=text('button','×');control.type='button';control.className='agenda-remove';
   control.setAttribute('aria-label','Delete '+title);
   control.onclick=()=>remove(item);
   card.append(control);
  }
  row.append(clock,card);agendaList.append(row);
 }
 container.append(agendaList);
 if(!showProgress)return;
 const updateProgress=(now=Date.now())=>{
  const upcoming=entries.find(item=>item.startAt>now);
  const next=upcoming?.startAt.getTime();
  const active=[];
  for(const {item,card,status} of timeline){
   let label='';
   let phase='';
   if(item.endAt<=now){label='Ended';phase='ended';}
   else if(item.startAt<=now){
    active.push(item);phase='current';label='Now · '+Math.ceil((item.endAt-now)/60000)+' min left';
   }
   else if(item.startAt.getTime()===next){
    phase='next';label='Up next · in '+Math.ceil((item.startAt-now)/60000)+' min';
   }
   card.dataset.phase=phase;
   if(status.textContent!==label)status.textContent=label;
   status.hidden=!label;
  }
  onProgress?.(active,upcoming);
 };
 updateProgress();
 return updateProgress;
 }
 const startHour=Math.min(8,...entries.map(item=>item.startAt.getHours()));
 const endHour=Math.max(18,...entries.map(item=>item.endAt.getHours()+1));
 const grid=document.createElement('div');grid.className='calendar-grid';
 for(let hour=startHour;hour<endHour;hour++){
  const row=text('div',time.format(new Date(2000,0,1,hour)));
  row.className='calendar-hour';grid.append(row);
  const events=entries.filter(item=>item.startAt.getHours()===hour);
  const slot=document.createElement('div');slot.className='calendar-slot';
  for(const item of events){
   const event=document.createElement('article');event.className='calendar-event';event.tabIndex=0;
   const title=item.title||item.label;
   const range=time.format(item.startAt)+' – '+time.format(item.endAt);
   event.append(text('strong',title));
   const detail=text('div',range+' · '+item.kind+(item.description?' · '+item.description:''));
   detail.className='calendar-detail';event.append(detail);
   try{
    const url=new URL(item.link);
    if(['http:','https:'].includes(url.protocol)&&!url.username&&!url.password){
     const link=text('a','Link');link.href=url.href;link.target='_blank';link.rel='noopener noreferrer';
     link.setAttribute('aria-label','Link for '+title);event.append(link);
    }
   }catch{}
   slot.append(event);
  }
  grid.append(slot);
 }
 container.append(grid);
}
