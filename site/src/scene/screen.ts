// The flat half of the picture: the editor on its screen, the rim around it, the room behind and
// the light the song throws, all shaded in one full-screen pass from two baked plates.

/** A triangle that covers the screen, for the passes with no geometry. */
export const quad = `#version 300 es
out vec2 uv;
void main(){
  uv=vec2(gl_VertexID==1?2.:0.,gl_VertexID==2?2.:0.);
  gl_Position=vec4(uv*2.-1.,0.,1.);
}`;

/** What every pass knows: the camera, the moment in the journey, the song's colours, and the
 *  backdrop the columns fade into. (`share` is how much of the full size it is drawn at, pace.ts.) */
export const shared = `
precision highp float;
uniform vec3 right,up,back,eye;
uniform vec2 origin,size;
uniform float lens,focus,day,approach,dive,inside,land,phone,share;
uniform vec3 dye,glaze,tone;
uniform float beat;
uniform sampler2D sleeves;
uniform float weights[6];
vec3 artwork(vec2 xy){
  vec3 c=vec3(0.);
  xy=clamp(xy,.004,.996);
  for(int j=0;j<6;j++){
    if(weights[j]>.0001){
      vec2 offset=vec2(j%3,j/3);
      c+=weights[j]*textureLod(sleeves,(xy+offset)/vec2(3.,2.),.25).rgb;
    }
  }
  return c;
}
// The covers' overall colour: four soft looks at each, well inside it.
vec3 coverLight(){
  vec3 c=vec3(0.);
  for(int j=0;j<6;j++){
    if(weights[j]>.0001){
      for(int k=0;k<4;k++){
        vec2 at=vec2(k%2,k/2)*.4+.3+vec2(j%3,j/3);
        c+=weights[j]*.25*textureLod(sleeves,at/vec2(3.,2.),6.).rgb;
      }
    }
  }
  return c;
}
float sq(float x){return x*x;}
float gauss(float x){return exp(-x*x);}
float saturate(float x){return clamp(x,0.,1.);}
float grain(vec2 p){return fract(52.982*fract(dot(p,vec2(.06711056,.00583715))))-.5;}
float rounded(vec2 p,vec2 b,float r){
  vec2 q=abs(p)-b+r;
  return length(max(q,0.))+min(0.,max(q.x,q.y))-r;
}
// Signed circle of confusion, relative to a 1600 px gate. Negative is near.
float coc(float z){
  float aperture=mix(mix(2.4,12.,approach),mix(18.,37.,inside),dive);
  float blur=aperture*(z-focus)/max(.01,z);
  return .5+clamp(blur,-23.,23.)/48.;
}
vec3 sky(vec2 uv){
  vec3 paper=vec3(.968,.953,.925);
  vec3 colour=mix(.023+.11*tone,mix(paper,tone,.25),day);
  float pool=gauss(length((uv-vec2(.63,.52))*vec2(1.82,1.53)));
  float band=gauss((.73-uv.y+.1*uv.x)*2.8);
  colour+=mix((tone*.41+dye*.065)*pool*(.75+land*.6),(.129*tone-.118)*pool,day);
  colour+=mix((.017+dye*.035),vec3(.023,.021,.015),day)*band;
  colour+=tone*.22*gauss(length((uv-vec2(.29,.5))*vec2(2.6,1.8)))*(1.-day);
  colour+=land*mix((tone-.09)*.59,(tone-1.)*.39,day)*gauss((uv.y-.34)*4.6);
  if(land>0.){
    float pitch=max(20.*share,size.y*.026);
    vec2 g=(uv-.5)*size/pitch;
    vec2 tile=fract(g)-.5;
    float aa=max(.032,.5/pitch);
    float die=1.-smoothstep(-aa,aa,rounded(tile,vec2(.433),.115));
    vec3 shine=artwork(vec2(.5,.52)+vec2(1.,-.93)*(floor(g)+.5)*.021);
    float pool=gauss((uv.y-.39)*2.47);
    colour+=land*pool*mix(dye*.045+shine*.092,(shine-1.)*.072,day)*(.56+.44*die);
    colour+=land*(die-.7)*(.016+.017*pool);
  }
  return colour;
}
`;

export const panel = `#version 300 es
${shared}
in vec2 uv;
uniform sampler2D project,tray;
out vec4 colour;
const float ratio=1.86/.064;
const vec2 center=vec2(-5.60,3.825);
const vec2 halfPanel=vec2(7.2,4.05);
float line(float d,float w,float aa){return 1.-smoothstep(w-aa,w+aa,abs(d));}
vec3 studio(vec2 p){
  // A broad source behind the panel, with its weight towards the top left.
  vec2 q=p-vec2(-5.3,6.6);
  vec2 edge=max(abs(q)-vec2(5.5,2.7),0.);
  float spill=1./(1.+.129*dot(edge,edge));
  vec2 s=(q-vec2(1.,-.6))*vec2(.144,.34);
  vec2 l=(q+vec2(5.8,-3.1))*vec2(.119,.235);
  vec2 f=(q-vec2(3.8,-5.7))*vec2(.19,.42);
  float shadow=exp(-dot(s,s));
  float lift=exp(-dot(l,l));
  float foot=exp(-dot(f,f));
  vec3 dark=vec3(.029,.032,.044)+tone*(.09+.39*spill-.39*shadow);
  dark+=dye*(.058*spill+.148*lift+.04*foot)+glaze*.048*foot;
  vec3 pale=vec3(.98,.966,.941)+(tone-1.)*(.055+.16*spill);
  pale+=.037*lift-.063*shadow+.018*foot;
  return mix(dark,pale,day)+grain(gl_FragCoord.xy)/224.;
}
vec3 metal(vec2 p,vec3 ray,float aa){
  vec2 q=p-center;
  vec2 slope=ray.xy/ray.z;
  float d=rounded(q,halfPanel,0.);
  float glass=rounded(q-slope*.032,halfPanel+.159,.157);
  float lip=rounded(q-slope*.075,halfPanel+.177,.171);
  float base=rounded(q-slope*.139,halfPanel+.189,.181);
  float rim=rounded(q-slope*.522,halfPanel+.19,.184);
  float glint=gauss((p.x+.41)*.37)+.15*gauss((p.x+8.)*.52);
  float ledge=smoothstep(-aa,aa,glass);
  float reflectivity=(.31+.74*glint)*(.33+.67*approach);
  vec3 chrome=vec3(.53,.61,.89)*reflectivity;
  vec3 body=mix(vec3(.012,.012,.029),vec3(.19,.187,.246),day);
  body+=chrome*(.13*line(rim,.05,aa)+.26*line(rim+.03,.011,aa));
  body+=chrome*(.73*line(base,.0045,aa)+.19*line(base+.024,.012,aa));
  body=mix(body,vec3(.019,.019,.045)+chrome*(.19*line(lip,.007,aa)+.35*line(glass,.006,aa)),1.-smoothstep(-aa,aa,lip));
  vec3 coating=vec3(.004,.004,.013)+vec3(.106,.143,.21)*gauss((p.x+1.12)*2.1)*gauss((p.y+.28)*7.);
  coating+=chrome*(.66*line(glass,.005,aa)+.1*line(glass+.016,.016,aa));
  coating+=day*vec3(.05,.05,.077);
  return mix(coating,body,ledge);
}
// A single continuous lattice covers the desktop and the extruded mark.
// The dark squares are shaded analytically, leaving only lit cells to instance.
vec3 display(vec2 p,float aa,vec2 dpx,vec2 dpy){
  vec2 xy=p*ratio;
  float r=length(xy);
  float grow=smoothstep(.38,.88,dive);
  vec2 q=abs(fract(xy/.112+.5)-.5);
  float fw=max(aa*ratio/.112,.006);
  float tile=rounded(q,vec2(.404),.091);
  float grid=1.-smoothstep(-fw,fw,tile);
  vec3 rgb=vec3(0.);
  if(grow<1.){
    vec2 detail=(p-vec2(.45,.42))/vec2(3.6,-1.35)+.5;
    float edge=max(abs(detail.x-.5),abs(detail.y-.5));
    float closeMix=smoothstep(.32,.68,approach)*(1.-smoothstep(.426,.496,edge));
    vec3 base=closeMix<1.?textureGrad(project,(p-center)/vec2(14.4,-8.1)+.5,dpx/vec2(14.4,-8.1),dpy/vec2(14.4,-8.1)).rgb:vec3(0.);
    if(closeMix>0.)base=mix(base,textureGrad(tray,detail,dpx/vec2(3.6,-1.35),dpy/vec2(3.6,-1.35)).rgb,closeMix);
    // Re-light just the coloured material in the artwork. Keep white
    // highlights and the entire taskbar in the baked photograph.
    float work=smoothstep(.316,.57,p.y);
    if(work>0.){
      float warm=max(0.,base.r-min(base.b,base.g));
      vec3 painted=base+warm*(mix(dye,glaze,.14)-vec3(1.,.04,.18))*.95;
      painted+=max(0.,warm)*.78*(dye-vec3(.76,.67,.67));
      painted+=max(0.,base.b-base.r)*.25*(dye-vec3(.17,.21,.9));
      base=mix(base,painted,work);
    }
    float visible=1.-smoothstep(.21,.6,fw);
    rgb=base*(1.+visible*mix(.57,1.21,grow)*(grid-.741));
    if(approach>0.){
      rgb+=(.012+.076*dye)*gauss((p.x+1.17)*1.62)*approach;
      rgb+=(.012+.069*dye)*gauss(r*.56)*approach;
    }
    if(day>0.)rgb+=day*vec3(.04,.04,.06)*gauss((p.x+.54)*1.4);
  }
  if(grow<=0.)return rgb;
  float skyFade=smoothstep(2.09,4.02,r);
  vec3 deck;
  if(skyFade>=1.)deck=sky(uv);
  else{
    float shine=gauss((xy.x+2.67)*1.66)*gauss((xy.y-.14)*1.2);
    float soft=gauss((xy.x-2.37)*1.48)*gauss((xy.y+.33)*.81);
    float occlusion=smoothstep(1.48,2.4,r);
    vec3 lacquer=(.009+.14*tone)+dye*(.58*shine+.35*soft)+glaze*.16*soft;
    lacquer+=dye*.13*gauss((r-1.91)*4.);
    vec3 enamel=mix(lacquer,mix(vec3(.91,.888,.845),tone,.53)+.16*shine+.064*soft,day)*(.48+.52*occlusion);
    float lip=line(tile-.021,.017,fw);
    deck=mix(mix(vec3(.009,.003,.022),vec3(.516,.493,.463),day),enamel,grid);
    deck+=dye*(.11+.18*beat)*gauss((r-2.06)*2.1)*grid*(1.-day*.84);
    deck+=vec3(.172,.159,.217)*lip*(.06+.81*soft+.3*shine+day*.55);
    if(skyFade>0.)deck=mix(deck,sky(uv),skyFade);
  }
  return mix(rgb,deck,grow);
}
float outerDist(vec2 q,vec2 slope){
  float rim=rounded(q-slope*.033,halfPanel+.159,.157);
  float bevel=rounded(q-slope*.115,halfPanel+.19,.184);
  float base=rounded(q-slope*.518,halfPanel+.19,.184);
  float outer=min(min(rim,bevel),base);
  // Fill the swept side wall at the two vanishing corners.
  float corner=clamp(dot(q-sign(q)*(halfPanel+.006),slope)/max(.0001,dot(slope,slope)),.115,.518);
  return min(outer,rounded(q-slope*corner,halfPanel+.19,.184));
}
vec4 background(vec3 ray,vec2 pos,vec2 dpx,vec2 dpy){
  float z=-eye.z/ray.z;
  vec2 q=pos-center;
  float aa=clamp(.62*length(abs(dpx)+abs(dpy)),.00001,.24);
  vec2 slope=ray.xy/ray.z;
  float screen=rounded(q,halfPanel,.038);
  float outer=outerDist(q,slope);
  float sMask=1.-smoothstep(-aa,aa,screen);
  float oMask=smoothstep(-aa,aa,outer);
  float skyMask=smoothstep(.37,.84,dive)*smoothstep(-.08,.04,screen);
  vec3 rgb=vec3(0.);
  if(skyMask<1.){
    if(oMask<1.){
      vec3 shell=sMask<1.?metal(pos,ray,aa):vec3(0.);
      vec3 surface=sMask>0.?display(pos,aa,dpx,dpy):vec3(0.);
      rgb=mix(shell,surface,sMask);
    }
    if(oMask>0.)rgb=mix(rgb,studio(pos-slope*5.93),oMask);
  }
  if(skyMask>0.)rgb=mix(rgb,sky(uv),skyMask);
  float blur=coc(z+oMask*ratio*5.93/max(.05,-ray.z));
  return vec4(rgb,blur);
}
vec3 distant(vec3 ray){
  vec3 col=sky(uv);
  vec2 p=(eye.xy+ray.xy*((5.8-eye.y)/max(.12,ray.y)));
  float height=eye.z+ray.z*((5.8-eye.y)/max(.12,ray.y));
  // The cover on the vanes continues up the back wall.
  vec2 at=(uv-.5)*vec2(size.x/size.y,1.);
  vec2 g=at*29.;
  vec2 pixel=(floor(g)+.5)/29.;
  vec2 xy=vec2(.5,.44)+pixel*vec2(.79,-1.13);
  // By day, and on a frame too narrow for all of it, only its light: there its picture's own
  // edges stood in the wall (a pale shape behind the player, a line right across a phone).
  float only=max(day,phone);
  vec3 art=only<1.?artwork(xy):vec3(0.);
  if(only>0.)art=mix(art,coverLight(),only);
  float tile=1.-smoothstep(-.03,.03,rounded(fract(g)-.5,vec2(.436),.1));
  float fall=gauss(length(at*vec2(1.05,2.4)));
  float amount=.035*fall;
  vec3 bright=mix(art*.79+.065*dye,.51+.49*art,day);
  col=mix(col,bright,amount*(.84+.16*tile));
  float halo=gauss(length((at+vec2(.31,.045))*vec2(1.47,2.65)));
  col+=mix(.131*dye,(art-1.)*.125,day)*halo;
  col+=mix(.081*dye,(art-1.)*.074,day)*gauss((uv.y-.47)*4.);
  // Scattered light from the key tops, well behind the focal plane.
  float id=floor(p.x/.222+.5);
  float x=p.x-id*.222;
  float n=fract(sin(id*34.7)*583.12);
  float y=height-(.45+.89*n+.35*sin(id*.43));
  vec3 tint=mix(dye,glaze,.4+.37*sin(id*3.1));
  float dotGlow=gauss(length(vec2(x,y))*10.);
  col+=mix(tint,(tint-1.)*.52,day)*(.37*dotGlow+.11*gauss(x*11.)*gauss((y+.32)*2.5))*(.2+.65*n);
  return col;
}
void main(){
  vec2 offset=(uv-origin)*vec2(1.,size.y/size.x);
  vec3 ray=-back+(right*offset.x+up*offset.y)*36./lens;
  vec3 bray=vec3(ray.xy,min(ray.z,-.0005));
  vec2 pos=(eye.xy+bray.xy*(-eye.z/bray.z))/ratio;
  vec2 dpx=dFdx(pos),dpy=dFdy(pos);
  float distFade=inside>0.?(ray.z>=-.0005?1.:smoothstep(.37,.95,inside)*smoothstep(-.44,-.095,ray.z)):0.;
  float landMix=smoothstep(.0,.79,land);
  if(landMix>=1.){
    float alpha=.68;
    if(distFade<1.){
      float aa=clamp(.62*length(abs(dpx)+abs(dpy)),.00001,.24);
      float oMask=smoothstep(-aa,aa,outerDist(pos-center,bray.xy/bray.z));
      alpha=mix(coc(-eye.z/bray.z+oMask*ratio*5.93/max(.05,-bray.z)),.68,distFade);
    }
    colour=vec4(sky(uv),alpha);
    return;
  }
  vec4 scene=distFade>=1.?vec4(distant(ray),.68):background(bray,pos,dpx,dpy);
  if(distFade>0.&&distFade<1.)scene=mix(scene,vec4(distant(ray),.68),distFade);
  colour=vec4(landMix>0.?mix(scene.rgb,sky(uv),landMix):scene.rgb,scene.a);
}`;
