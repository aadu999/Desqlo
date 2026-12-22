#include <gtk/gtk.h>
#include "forms.h"
#include "classic.h"
static GtkWidget *window,*book,*box,*buttons,*state,*url,*output,*entries[9][5];
static GtkWidget *spinner,*notice,*notice_icon,*notice_title,*connection,*connection_icon;
static GtkWidget *last_action,*notice_pane;
static GtkWidget *gateway_start,*gateway_stop,*gateway_open,*port_row,*port_toggle;
static GtkWidget *window_minimize,*window_maximize,*window_close,*window_logo;
static char saved_port[6];
static gboolean is_agent,has_primary;
static void add(GtkWidget *parent,GtkWidget *widget,int stretch){
    gtk_box_pack_start(GTK_BOX(parent),widget,stretch,TRUE,0);
}
static GtkWidget *label(const char *title){
    GtkWidget *w=gtk_label_new(title);
    gtk_label_set_xalign(GTK_LABEL(w),0);
    gtk_label_set_line_wrap(GTK_LABEL(w),TRUE);
    gtk_label_set_max_width_chars(GTK_LABEL(w),78);
    return w;
}
static GtkWidget *rail,*title,*description,*nav[9];
static const char *hints[9],*names[9];
static void style(GtkWidget *w,const char *name){
    gtk_style_context_add_class(gtk_widget_get_style_context(w),name);
}
static void toggle_style(GtkWidget *widget,const char *name,gboolean enabled){
    GtkStyleContext *ctx=gtk_widget_get_style_context(widget);
    if(enabled)gtk_style_context_add_class(ctx,name);
    else gtk_style_context_remove_class(ctx,name);
}
// Use the widget draw context directly. No icon-theme lookups or shared
// bitmap surfaces, even on minimal desktops without symbolic icon themes.
static gboolean draw_icon(GtkWidget *image,cairo_t *c,gpointer data){
    const char *name=g_object_get_data(G_OBJECT(image),"desqlo-icon");
    cairo_save(c);
    cairo_translate(c,(gtk_widget_get_allocated_width(image)-18)/2,
                      (gtk_widget_get_allocated_height(image)-18)/2);
    cairo_set_source_rgb(c,0.62,0.80,0.88);
    cairo_set_line_width(c,1.6);
    cairo_set_line_cap(c,CAIRO_LINE_CAP_ROUND);
    cairo_set_line_join(c,CAIRO_LINE_JOIN_ROUND);
    if(g_str_equal(name,"Minimize")){
        cairo_move_to(c,4,12);cairo_line_to(c,14,12);
    }else if(g_str_equal(name,"Maximize")){
        cairo_rectangle(c,4,4,10,10);
    }else if(g_str_equal(name,"Restore")){
        cairo_rectangle(c,3,6,9,9);
        cairo_move_to(c,6,6);cairo_line_to(c,6,3);cairo_line_to(c,15,3);
        cairo_line_to(c,15,12);cairo_line_to(c,12,12);
    }else if(g_str_equal(name,"Close")){
        cairo_set_source_rgb(c,1,0.94,0.95);
        cairo_move_to(c,4,4);cairo_line_to(c,14,14);
        cairo_move_to(c,14,4);cairo_line_to(c,4,14);
    }else if(g_str_has_prefix(name,"network-server")){
        cairo_rectangle(c,2,3,14,5);cairo_rectangle(c,2,10,14,5);
        cairo_move_to(c,5,5.5);cairo_line_to(c,6,5.5);cairo_move_to(c,5,12.5);cairo_line_to(c,6,12.5);
    }else if(g_str_has_prefix(name,"computer") || g_str_has_prefix(name,"video-display")){
        cairo_rectangle(c,2,3,14,9);cairo_move_to(c,9,12);cairo_line_to(c,9,15);
        cairo_move_to(c,5,15);cairo_line_to(c,13,15);
    }else if(g_str_has_prefix(name,"changes-prevent")){
        cairo_rectangle(c,4,8,10,8);cairo_arc(c,9,7,3,G_PI,2*G_PI);
    }else if(g_str_has_prefix(name,"weather")){
        cairo_arc(c,6,10,4,G_PI_2,1.5*G_PI);cairo_arc(c,10,7,4,G_PI,2*G_PI);
        cairo_arc(c,13,11,3,-G_PI_2,G_PI_2);cairo_close_path(c);
    }else if(g_str_has_prefix(name,"avatar")){
        cairo_arc(c,9,5,3,0,2*G_PI);cairo_new_sub_path(c);cairo_arc(c,9,16,6,G_PI,2*G_PI);
    }else if(g_str_has_prefix(name,"applications-science")){
        cairo_move_to(c,9,2);cairo_line_to(c,11,7);cairo_line_to(c,16,9);cairo_line_to(c,11,11);
        cairo_line_to(c,9,16);cairo_line_to(c,7,11);cairo_line_to(c,2,9);cairo_line_to(c,7,7);cairo_close_path(c);
    }else if(g_str_has_prefix(name,"network-wireless")){
        for(int r=2;r<=12;r+=5){cairo_new_sub_path(c);cairo_arc(c,9,15,r,1.3*G_PI,1.7*G_PI);}
    }else if(g_str_has_prefix(name,"network-wired") || g_str_has_prefix(name,"view-grid")){
        for(int i=0;i<4;i++)cairo_rectangle(c,3+7*(i%2),3+7*(i/2),5,5);
    }else if(g_str_has_prefix(name,"network-transmit")){
        cairo_move_to(c,2,6);cairo_line_to(c,16,6);cairo_line_to(c,13,3);
        cairo_move_to(c,16,12);cairo_line_to(c,2,12);cairo_line_to(c,5,15);
    }else if(g_str_has_prefix(name,"list-add")){
        cairo_move_to(c,3,9);cairo_line_to(c,15,9);cairo_move_to(c,9,3);cairo_line_to(c,9,15);
    }else if(g_str_has_prefix(name,"preferences-system")){
        for(int y=4;y<=14;y+=5){
            int x=y==9?12:6;
            cairo_move_to(c,2,y);cairo_line_to(c,x-2,y);
            cairo_move_to(c,x+2,y);cairo_line_to(c,16,y);
            cairo_new_sub_path(c);cairo_arc(c,x,y,2,0,2*G_PI);
        }
    }else if(g_str_has_prefix(name,"document-edit")){
        cairo_move_to(c,2,16);cairo_line_to(c,3,12);cairo_line_to(c,13,2);
        cairo_line_to(c,16,5);cairo_line_to(c,6,15);cairo_close_path(c);
        cairo_move_to(c,11,4);cairo_line_to(c,14,7);
    }else if(g_str_has_prefix(name,"appointment-soon")){
        cairo_arc(c,9,9,7,0,2*G_PI);cairo_move_to(c,9,5);cairo_line_to(c,9,9);cairo_line_to(c,12,11);
    }else if(g_str_has_prefix(name,"content-loading")){
        for(int x=3;x<=15;x+=6){cairo_new_sub_path(c);cairo_arc(c,x,9,1,0,2*G_PI);}
    }else if(g_str_has_prefix(name,"emblem-ok")){
        cairo_set_source_rgb(c,0.38,0.93,0.80);
        cairo_move_to(c,3,9);cairo_line_to(c,7,13);cairo_line_to(c,15,5);
    }else if(g_str_has_prefix(name,"media-playback-stop")){
        cairo_rectangle(c,4,4,10,10);
    }else if(g_str_has_prefix(name,"dialog")){
        if(g_str_has_prefix(name,"dialog-warning"))cairo_set_source_rgb(c,1,0.70,0.55);
        else {cairo_translate(c,18,18);cairo_rotate(c,G_PI);}
        cairo_arc(c,9,9,7,0,2*G_PI);cairo_move_to(c,9,6);cairo_line_to(c,9,9);cairo_move_to(c,9,12);cairo_line_to(c,9,12);
    }else cairo_arc(c,9,9,6,0,2*G_PI);
    cairo_stroke(c);
    cairo_restore(c);
    return FALSE;
}
static void set_icon(GtkWidget *image,const char *name){
    if(g_strcmp0(g_object_get_data(G_OBJECT(image),"desqlo-icon"),name)==0)return;
    g_object_set_data_full(G_OBJECT(image),"desqlo-icon",g_strdup(name),g_free);
    gtk_widget_queue_draw(image);
}
static GtkWidget *icon(const char *name){
    GtkWidget *image=gtk_drawing_area_new();
    gtk_widget_set_size_request(image,18,18);
    set_icon(image,name);
    g_signal_connect(image,"draw",G_CALLBACK(draw_icon),NULL);
    return image;
}
static const char *tab_icon(const char *name){
    static const char *items[][2]={
        {"Gateway","network-server-symbolic"},{"This computer","computer-symbolic"},
        {"Session","video-display-symbolic"},{"Browser MFA","changes-prevent-symbolic"},
        {"Cloudflare","weather-overcast-symbolic"},{"Account","avatar-default-symbolic"},
        {"AI providers","applications-science-symbolic"},{"Anywhere","network-wireless-symbolic"},{"Direct HTTPS","network-wired-symbolic"},
        {"Reverse proxy","network-transmit-receive-symbolic"},{"Enroll","list-add-symbolic"},
        {"Tools","preferences-system-symbolic"},{"FreeHand","document-edit-symbolic"},
        {"Workspaces","view-grid-symbolic"}
    };
    for(guint i=0;i<G_N_ELEMENTS(items);i++)
        if(g_str_equal(items[i][0],name))return items[i][1];
    return "preferences-other-symbolic";
}
static void navigate(GtkButton *sender,gpointer data){
    int index=GPOINTER_TO_INT(data);
    if(index<0||index>page)return;
    for(int i=0;i<=page;i++){
        toggle_style(nav[i],"active",i==index);
        atk_object_notify_state_change(gtk_widget_get_accessible(nav[i]),ATK_STATE_SELECTED,i==index);
    }
    gtk_notebook_set_current_page(GTK_NOTEBOOK(book),index);
    gtk_label_set_text(GTK_LABEL(title),heading(names[index]));
    gtk_label_set_text(GTK_LABEL(description),hints[index]);
}
static void tab(const char *name,const char *hint){
    page++;
    has_primary=FALSE;
    names[page]=name;hints[page]=hint;
    GtkWidget *item=nav[page]=gtk_button_new();
    GtkWidget *content=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,11);
    add(content,icon(tab_icon(name)),0);
    add(content,label(name),1);
    gtk_container_add(GTK_CONTAINER(item),content);
    atk_object_set_name(gtk_widget_get_accessible(item),name);
    atk_object_set_description(gtk_widget_get_accessible(item),hint);
    style(item,"nav");add(rail,item,0);
    g_signal_connect(item,"clicked",G_CALLBACK(navigate),GINT_TO_POINTER(page));
    box=gtk_box_new(GTK_ORIENTATION_VERTICAL,9);
    gtk_notebook_append_page(GTK_NOTEBOOK(book),box,NULL);
}
static void row(void){buttons=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,8);add(box,buttons,0);}
static void section(const char *heading,const char *note){
    if(!is_agent && page==0){
        GtkWidget *card=gtk_box_new(GTK_ORIENTATION_VERTICAL,12);
        style(card,"pair-card");
        gtk_widget_set_margin_top(card,10);
        add(box,card,0);
        box=card;
    }
    GtkWidget *text=label(heading);style(text,"subhead");
    gtk_widget_set_margin_top(text,6);
    add(box,text,0);add(box,label(note),0);
}
static void bindfield(int i,const char *title,GtkWidget *e){
    row();GtkWidget *l=label(title);gtk_widget_set_size_request(l,155,-1);
    style(l,"field-title");add(buttons,l,0);add(buttons,e,1);entries[page][i]=e;
    gtk_label_set_mnemonic_widget(GTK_LABEL(l),e);
    atk_object_set_name(gtk_widget_get_accessible(e),title);
}
static void choose(GtkButton *sender,gpointer data){
    GtkWidget *e=GTK_WIDGET(data);
    int dir=GPOINTER_TO_INT(g_object_get_data(G_OBJECT(e),"dir"));
    GtkWidget *picker=gtk_file_chooser_dialog_new("Select a local path",GTK_WINDOW(window),
        dir?GTK_FILE_CHOOSER_ACTION_SELECT_FOLDER:GTK_FILE_CHOOSER_ACTION_OPEN,
        "Cancel",GTK_RESPONSE_CANCEL,"Select",GTK_RESPONSE_ACCEPT,NULL);
    if(gtk_dialog_run(GTK_DIALOG(picker))==GTK_RESPONSE_ACCEPT){
        char *s=gtk_file_chooser_get_filename(GTK_FILE_CHOOSER(picker));
        if(s){gtk_entry_set_text(GTK_ENTRY(e),s);g_free(s);}
    }
    gtk_widget_destroy(picker);
}
static void field(int i,const char *title,const char *initial,int kind){
    GtkWidget *e=gtk_entry_new();
    gtk_entry_set_visibility(GTK_ENTRY(e),kind!=1);
    gtk_entry_set_text(GTK_ENTRY(e),initial);bindfield(i,title,e);
    if(!is_agent && page==0 && i==0){
        port_row=buttons;
        g_strlcpy(saved_port,initial,sizeof saved_port);
        gtk_entry_set_input_purpose(GTK_ENTRY(e),GTK_INPUT_PURPOSE_DIGITS);
        gtk_widget_set_tooltip_text(e,"Use the original port for paired browsers.");
    }
    if(kind>1){
        g_object_set_data(G_OBJECT(e),"dir",GINT_TO_POINTER(kind==2));
        GtkWidget *b=gtk_button_new_with_label("Browse");
        g_signal_connect(b,"clicked",G_CALLBACK(choose),e);add(buttons,b,0);
    }
}
static void choice(int i,const char *title,const char *options){
    GtkWidget *e=gtk_combo_box_text_new();char **s=g_strsplit(options,"|",-1);
    for(int j=0;s[j];j++)gtk_combo_box_text_append(GTK_COMBO_BOX_TEXT(e),s[j],s[j]);
    gtk_combo_box_set_active(GTK_COMBO_BOX(e),0);g_strfreev(s);bindfield(i,title,e);
}
// Block repeated submissions even before the worker publishes its first update.
static void progress(gboolean running){
    busy=running;
    gtk_widget_set_sensitive(book,!running);
    gtk_widget_set_visible(spinner,running);
    gtk_widget_set_visible(notice_icon,!running);
    if(running)gtk_spinner_start(GTK_SPINNER(spinner));
    else gtk_spinner_stop(GTK_SPINNER(spinner));
}
static void clicked(GtkButton *sender,gpointer data){
    if(busy)return;
    int n=GPOINTER_TO_INT(data),tab=gtk_notebook_get_current_page(GTK_NOTEBOOK(book));
    if(!is_agent&&n>=60&&n<=68){
        if(n-60<=page){
            navigate(NULL,GINT_TO_POINTER(n-60));
            gtk_widget_grab_focus(nav[n-60]);
        }
        return;
    }
    const char *prompt=confirmation(n);
    if(prompt){
        const char *action=gtk_button_get_label(sender);
        GtkWidget *d=gtk_message_dialog_new(GTK_WINDOW(window),GTK_DIALOG_MODAL,
            GTK_MESSAGE_QUESTION,GTK_BUTTONS_NONE,"%s",action);
        gtk_message_dialog_format_secondary_text(GTK_MESSAGE_DIALOG(d),"%s",prompt);
        gtk_dialog_add_buttons(GTK_DIALOG(d),"Cancel",GTK_RESPONSE_CANCEL,action,GTK_RESPONSE_OK,NULL);
        gtk_dialog_set_default_response(GTK_DIALOG(d),GTK_RESPONSE_CANCEL);
        int ok=gtk_dialog_run(GTK_DIALOG(d));gtk_widget_destroy(d);if(ok!=GTK_RESPONSE_OK)return;
    }
    const char *args[5];
    for(int i=0;i<5;i++){
        GtkWidget *e=entries[tab][i];
        args[i]=!e?"":GTK_IS_ENTRY(e)?gtk_entry_get_text(GTK_ENTRY(e)):gtk_combo_box_get_active_id(GTK_COMBO_BOX(e));
    }
    last_action=GTK_WIDGET(sender);
    beginAction();
    submit(n,tab,args);
    if(n==56||n==57)gtk_entry_set_text(GTK_ENTRY(entries[tab][0]),"");
    progress(TRUE);
    gtk_label_set_text(GTK_LABEL(notice_title),gtk_button_get_label(sender));
    for(int i=0;i<5;i++){
        GtkWidget *e=entries[tab][i];if(e&&GTK_IS_ENTRY(e)&&!gtk_entry_get_visibility(GTK_ENTRY(e)))gtk_entry_set_text(GTK_ENTRY(e),"");
    }
}
static void toggle_port(GtkToggleButton *toggle,gpointer data){
    gboolean edit=gtk_toggle_button_get_active(toggle);
    gtk_widget_set_visible(port_row,edit);
    gtk_button_set_label(GTK_BUTTON(toggle),edit?"Cancel edit":"Edit port");
    if(edit){
        gtk_widget_grab_focus(entries[0][0]);
        gtk_editable_select_region(GTK_EDITABLE(entries[0][0]),0,-1);
    }else gtk_entry_set_text(GTK_ENTRY(entries[0][0]),saved_port);
}
static void button(int n,const char *title){
    GtkWidget *b=gtk_button_new_with_label(title);
    if((primary(n)||(is_agent&&n==25))&&!has_primary){
        style(b,"suggested-action");
        has_primary=TRUE;
    }else if(n==7||n==13||n==27||n==29)style(b,"remove");
    if(!is_agent && page==0){
        switch(n){
        case 1:
            gateway_start=b;
            port_toggle=gtk_toggle_button_new_with_label("Edit port");
            g_signal_connect(port_toggle,"toggled",G_CALLBACK(toggle_port),NULL);
            add(buttons,port_toggle,0);
            break;
        case 2: gateway_stop=b;style(b,"remove");break;
        case 8: gateway_open=b;style(b,"suggested-action");break;
        case 10: style(b,"pair");break;
        }
    }
    add(buttons,b,0);g_signal_connect(b,"clicked",G_CALLBACK(clicked),GINT_TO_POINTER(n));
    if(!is_agent && page==0 && (n==1 || n==8))gtk_box_reorder_child(GTK_BOX(buttons),b,0);
}
// Keep buttons in their original form so command arguments and confirmations
// stay bound to Gateway. No lifecycle action while the first snapshot is pending.
static void gateway_controls(gboolean stopped,gboolean running,const char *status){
    // A start from another page can bypass the port editor. Trust the actual
    // snapshot port, while leaving a visible draft untouched on refresh.
    const char *port=strstr(status,"Port ");
    if(port){
        port+=5;
        size_t digits=strspn(port,"0123456789");
        if(digits && digits<sizeof saved_port)g_strlcpy(saved_port,port,digits+1);
    }
    gtk_widget_set_visible(gateway_start,stopped);
    gtk_widget_set_visible(gateway_open,running);
    gtk_widget_set_visible(gateway_stop,running);
    gtk_widget_set_visible(port_toggle,stopped);
    if(!stopped)gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(port_toggle),FALSE);
    gboolean editing=stopped && gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(port_toggle));
    gtk_widget_set_visible(port_row,editing);
    if(!editing && strcmp(gtk_entry_get_text(GTK_ENTRY(entries[0][0])),saved_port))
        gtk_entry_set_text(GTK_ENTRY(entries[0][0]),saved_port);
}
void update_panel(const char *s,const char *u,const char *d){
    gboolean stopped=strstr(s,"Stopped")!=NULL;
    gboolean warning=routeIssue(s),pending=routePending(s);
    gboolean working=inProgress(d);
    gboolean failed=!working && activityIssue(d);
    gtk_label_set_text(GTK_LABEL(state),s);
    gtk_label_set_text(GTK_LABEL(url),u);
    toggle_style(connection,"online",!stopped && !warning && !pending);
    toggle_style(connection,"problem",warning);
    toggle_style(connection,"pending",pending);
    set_icon(connection_icon,warning?
        "dialog-warning-symbolic":pending?"appointment-soon-symbolic":stopped?
        "media-playback-stop-symbolic":"emblem-ok-symbolic");
    if(!is_agent)gateway_controls(stopped,strstr(s,"Running")!=NULL,s);
    progress(working);
    toggle_style(notice,"problem",failed);
    toggle_style(notice,"pending",working);
    set_icon(notice_icon,failed?
        "dialog-warning-symbolic":"dialog-information-symbolic");
    const char *action=last_action?gtk_button_get_label(GTK_BUTTON(last_action)):NULL;
    gtk_label_set_text(GTK_LABEL(notice_title),failed?"Needs attention":
        working?(action?action:"Working…"):"Latest update");
    if(!working&&last_action){
        GtkWidget *focus=last_action;
        if(!is_agent && (focus==gateway_start || focus==gateway_stop))
            focus=stopped?gateway_start:gateway_open;
        if(gtk_widget_get_mapped(focus))gtk_widget_grab_focus(focus);
        last_action=NULL;
    }
    // Keep feedback compact. Expand multi-line logs without letting the full
    // history push the active form off the screen.
    gboolean detailed=strchr(d,'\n')!=NULL || g_utf8_strlen(d,-1)>165;
    gtk_widget_set_size_request(notice_pane,-1,detailed?128:44);
    GtkTextBuffer *buf=gtk_text_view_get_buffer(GTK_TEXT_VIEW(output));
    gtk_text_buffer_set_text(buf,d,-1);
    GtkTextIter start;
    gtk_text_buffer_get_start_iter(buf,&start);
    gtk_text_view_scroll_to_iter(GTK_TEXT_VIEW(output),&start,0,TRUE,0,0);
}
static gboolean expire(gpointer d){gtk_dialog_response(GTK_DIALOG(d),GTK_RESPONSE_CANCEL);return G_SOURCE_REMOVE;}
void show_qr(const char *value,const char *description,const unsigned char *data,int size,int verify){
    GtkWidget *d=gtk_dialog_new_with_buttons(verify?"Verify browser":(!strncmp(value,"https://",8)?"Dashboard":"Pair device"),GTK_WINDOW(window),GTK_DIALOG_MODAL,
        verify?"Cancel":"Done",GTK_RESPONSE_CANCEL,NULL);
    GtkWidget *c=gtk_dialog_get_content_area(GTK_DIALOG(d));
    gtk_container_set_border_width(GTK_CONTAINER(c),18);gtk_box_set_spacing(GTK_BOX(c),10);
    add(c,label(description),0);
    int scale=280/size,w=size*scale;
    GdkPixbuf *buf=gdk_pixbuf_new(GDK_COLORSPACE_RGB,FALSE,8,w,w);
    for(int y=0;y<w;y++)for(int x=0;x<w;x++)
        memset(gdk_pixbuf_get_pixels(buf)+y*gdk_pixbuf_get_rowstride(buf)+x*3,data[y/scale*size+x/scale],3);
    add(c,gtk_image_new_from_pixbuf(buf),0);g_object_unref(buf);
    GtkWidget *v=label(value);gtk_label_set_selectable(GTK_LABEL(v),TRUE);
    gtk_label_set_line_wrap_mode(GTK_LABEL(v),PANGO_WRAP_CHAR);add(c,v,0);
    GtkWidget *code=gtk_entry_new();
    if(verify){
        gtk_entry_set_visibility(GTK_ENTRY(code),FALSE);
        gtk_entry_set_placeholder_text(GTK_ENTRY(code),"Six-digit authenticator code");
        gtk_entry_set_max_length(GTK_ENTRY(code),6);add(c,code,0);
        gtk_dialog_add_button(GTK_DIALOG(d),"Verify and pair",GTK_RESPONSE_ACCEPT);
    }else gtk_widget_destroy(code);
    gtk_widget_show_all(d);
    guint timer=g_timeout_add_seconds(verify?180:300,expire,d);
    int result=gtk_dialog_run(GTK_DIALOG(d));
    if(g_main_context_find_source_by_id(NULL,timer))g_source_remove(timer);
    const char *args[5]={verify?gtk_entry_get_text(GTK_ENTRY(code)):"","","","",""};
    beginAction();
    perform(context,verify && result==GTK_RESPONSE_ACCEPT?26:28,args);
    progress(TRUE);
    gtk_widget_destroy(d);
}
static gboolean tick(gpointer ptr){refresh(context);return TRUE;}
static gboolean draw(GtkWidget *w,cairo_t *c,gpointer role){
    illustrate(c,GPOINTER_TO_INT(role));return FALSE;
}
static GtkWidget *art(int role){
    GtkWidget *area=gtk_drawing_area_new();
    gtk_widget_set_size_request(area,role==BRAND?28:156,role==BRAND?32:106);
    g_signal_connect(area,"draw",G_CALLBACK(draw),GINT_TO_POINTER(role));
    return area;
}
static void theme(void){
    GtkCssProvider *css=gtk_css_provider_new();
    gtk_css_provider_load_from_data(css,
      "#desqlo, #desqlo notebook, #desqlo stack {background:#101827;color:#eff5ff;border:none;}"
      "#desqlo headerbar {background:#0d1523;min-height:40px;padding:2px 9px 2px 15px;"
      "border:none;border-bottom:1px solid #223046;box-shadow:none;}"
      "#desqlo headerbar label {font-size:13px;color:#d7e6f5;font-weight:bold;text-shadow:none;}"
      "#desqlo headerbar button {min-width:30px;min-height:30px;padding:0;border-radius:16px;"
      "background:#192639;border:1px solid transparent;}"
      "#desqlo headerbar button:hover {background:#30465e;}"
      "#desqlo headerbar button.dismiss {background:#432637;}"
      "#desqlo headerbar button.dismiss:hover {background:#bb3046;}"
      "#desqlo headerbar button:focus {border-color:#60edcd;}"
      "#desqlo .rail {background:#0a111f;border-right:1px solid #223046;}"
      "#desqlo label {font-size:14px;color:#adc0d7;}"
      "#desqlo .brand {font-size:23px;font-weight:bold;color:#f5f9ff;}"
      "#desqlo .title {font-size:29px;font-weight:bold;color:#f5f9ff;}"
      "#desqlo .subhead {font-size:18px;font-weight:bold;color:#eff5ff;}"
      "#desqlo .section {font-size:11px;font-weight:bold;color:#8ea4c2;}"
      "#desqlo .mint {color:#60edcd;}"
      "#desqlo .field-title, #desqlo button label {color:#e2edf9;font-size:13px;font-weight:bold;}"
      "#desqlo entry, #desqlo button {background:#1e2b3e;color:#eff5ff;border:1px solid #31435c;"
      "box-shadow:none;text-shadow:none;border-radius:10px;min-height:36px;padding:0 13px;}"
      "#desqlo entry {background:#0d1523;caret-color:#60edcd;}"
      "#desqlo entry selection {background:#285a62;color:#ffffff;}"
      "#desqlo entry:focus {border-color:#60edcd;}"
      "#desqlo button.nav {background:transparent;border-color:transparent;min-height:45px;color:#93abc7;}"
      "#desqlo button.nav label {color:#a8bbd3;font-size:14px;}"
      "#desqlo button:hover {background:#293b52;border-color:#485e78;}"
      "#desqlo button.nav:hover {background:#162338;}"
      "#desqlo button.nav.active {background:#103633;border-color:#20524e;color:#60edcd;}"
      "#desqlo button.nav.active label {color:#76f2d9;}"
      "#desqlo button.suggested-action {background:#60edcd;border-color:#60edcd;}"
      "#desqlo button.suggested-action:hover {background:#91f8e1;border-color:#91f8e1;}"
      "#desqlo button.suggested-action label {color:#071d24;}"
      "#desqlo button.remove label {color:#ffb4b8;}"
      "#desqlo button.remove:hover {background:#442433;border-color:#844252;}"
      "#desqlo entry:focus,#desqlo button:focus {outline:2px solid #8dcfff;outline-offset:-3px;}"
      "#desqlo button.suggested-action:focus {outline-color:#075064;}"
      "#desqlo notebook:disabled {opacity:0.63;}"
      "#desqlo .connection,#desqlo .notice {background:#152134;border:1px solid #273950;"
      "border-radius:13px;padding:10px 15px;color:#93abc7;}"
      "#desqlo .connection.online {color:#60edcd;}"
      "#desqlo .connection.problem,#desqlo .connection.problem label {color:#ffb38e;}"
      "#desqlo .connection.pending,#desqlo .connection.pending label {color:#83caff;}"
      "#desqlo .address {font-size:13px;color:#b3c5dd;}"
      "#desqlo .online .address {color:#60edcd;}"
      "#desqlo .pair-card {background:#152134;border:1px solid #273950;border-radius:15px;padding:14px 18px 18px;}"
      "#desqlo button.pair {background:#103633;border-color:#287065;}"
      "#desqlo button.pair:hover {background:#184d49;}"
      "#desqlo button.pair label {color:#76f2d9;}"
      "#desqlo .notice {background:#0d1625;}"
      "#desqlo .notice .field-title {color:#8dcfff;}"
      "#desqlo .notice.problem {background:#281b29;color:#ffb4b8;border-color:#754054;}"
      "#desqlo .notice.problem label {color:#ffb4b8;}"
      "#desqlo .notice.pending {border-color:#287065;}"
      "#desqlo .notice.pending label,#desqlo spinner {color:#60edcd;}"
      "#desqlo textview, #desqlo text {color:#c6d5e9;background:transparent;font-size:14px;}"
      "#desqlo text selection {background:#285a62;color:#ffffff;}",-1,NULL);
    gtk_style_context_add_provider_for_screen(gtk_widget_get_screen(window),GTK_STYLE_PROVIDER(css),
                                               GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    g_object_unref(css);
}
static void set_role_icon(GtkWindow *top,int agent){
#ifdef DESQLO_ROLE_ICONS
    const guchar *png=agent?desqlo_agent_png:desqlo_server_png;
    gsize size=agent?sizeof desqlo_agent_png:sizeof desqlo_server_png;
    GdkPixbufLoader *loader=gdk_pixbuf_loader_new_with_type("png",NULL);
    if(loader){
        gboolean loaded=gdk_pixbuf_loader_write(loader,png,size,NULL);
        if(gdk_pixbuf_loader_close(loader,NULL) && loaded){
            GdkPixbuf *pixbuf=gdk_pixbuf_loader_get_pixbuf(loader);
            if(pixbuf){
                gtk_window_set_default_icon(pixbuf);
                gtk_window_set_icon(top,pixbuf);
                g_object_unref(loader);
                return;
            }
        }
        g_object_unref(loader);
    }
#endif
    // Standalone GTK harnesses may compile without the Cargo-generated header.
    const char *name=agent?"desqlo":"desqlo-server";
    gtk_window_set_default_icon_name(name);
    gtk_window_set_icon_name(top,name);
}
static void window_action(GtkWidget *button,gpointer data){
    GtkWindow *top=GTK_WINDOW(window);
    if(button==window_close)gtk_window_close(top);
    else if(button==window_minimize)gtk_window_iconify(top);
    else if(gtk_window_is_maximized(top))gtk_window_unmaximize(top);
    else gtk_window_maximize(top);
}
static void describe_control(GtkWidget *button,const char *name){
    gtk_widget_set_tooltip_text(button,name);
    atk_object_set_name(gtk_widget_get_accessible(button),name);
}
static GtkWidget *window_control(GtkHeaderBar *bar,const char *name){
    GtkWidget *button=gtk_button_new();
    gtk_widget_set_valign(button,GTK_ALIGN_CENTER);
    gtk_widget_set_can_focus(button,TRUE);
    gtk_container_add(GTK_CONTAINER(button),icon(name));
    describe_control(button,name);
    g_signal_connect(button,"clicked",G_CALLBACK(window_action),NULL);
    gtk_header_bar_pack_end(bar,button);
    return button;
}
static void maximized_changed(GtkWindow *top,GParamSpec *spec,gpointer data){
    const char *name=gtk_window_is_maximized(top)?"Restore":"Maximize";
    describe_control(window_maximize,name);
    set_icon(gtk_bin_get_child(GTK_BIN(window_maximize)),name);
}
static void title_bar(GtkWindow *top,const char *name){
    // Retain GTK's native drag, double-click and resize handling. Draw the
    // controls ourselves so a missing theme or decoration layout cannot hide them.
    GtkHeaderBar *bar=GTK_HEADER_BAR(gtk_header_bar_new());
    gtk_header_bar_set_show_close_button(bar,FALSE);
    gtk_header_bar_set_has_subtitle(bar,FALSE);
    gtk_header_bar_set_custom_title(bar,gtk_label_new(name));
    GdkPixbuf *logo=gtk_window_get_icon(top);
    if(logo){
        GdkPixbuf *scaled=gdk_pixbuf_scale_simple(logo,24,24,GDK_INTERP_BILINEAR);
        window_logo=gtk_image_new_from_pixbuf(scaled);
        g_object_unref(scaled);
    }else window_logo=art(BRAND);
    gtk_header_bar_pack_start(bar,window_logo);
    window_close=window_control(bar,"Close");
    style(window_close,"dismiss");
    window_maximize=window_control(bar,"Maximize");
    window_minimize=window_control(bar,"Minimize");
    g_signal_connect(top,"notify::is-maximized",G_CALLBACK(maximized_changed),NULL);
    gtk_window_set_titlebar(top,GTK_WIDGET(bar));
    gtk_widget_show_all(GTK_WIDGET(bar));
}
void show_panel(void *data,int agent,const char *h,const char *id,const char *port,const char *initial){
    // GTK 3 uses the program name for Wayland app_id when no GtkApplication
    // is registered. Use the same desktop file stem for the X11 class.
    const char *app_id=agent?"one.desqlo.Agent":"one.desqlo.Server";
    const char *app_name=agent?"Desqlo Agent":"Desqlo Server";
    g_set_prgname(app_id);
    g_set_application_name(app_name);
    if(!gtk_init_check(NULL,NULL))return;
    gdk_set_program_class(app_id);
    context=data;is_agent=agent;
    window=gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_widget_set_name(window,"desqlo");theme();
    gtk_window_set_title(GTK_WINDOW(window),app_name);
    set_role_icon(GTK_WINDOW(window),agent);
    title_bar(GTK_WINDOW(window),app_name);
    gtk_window_set_default_size(GTK_WINDOW(window),1024,730);
    GtkWidget *root=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,0);
    gtk_container_add(GTK_CONTAINER(window),root);
    rail=gtk_box_new(GTK_ORIENTATION_VERTICAL,6);style(rail,"rail");
    gtk_widget_set_size_request(rail,215,-1);add(root,rail,0);
    GtkWidget *brand=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,9);
    gtk_widget_set_margin_top(brand,26);gtk_widget_set_margin_start(brand,25);
    add(brand,art(BRAND),0);
    GtkWidget *logo=label("Desqlo");style(logo,"brand");add(brand,logo,0);add(rail,brand,0);
    GtkWidget *config=label(agent?"AGENT SETTINGS":"SERVER SETTINGS");style(config,"section");
    gtk_widget_set_margin_start(config,25);gtk_widget_set_margin_top(config,37);
    gtk_widget_set_margin_bottom(config,10);add(rail,config,0);
    GtkWidget *body=gtk_box_new(GTK_ORIENTATION_VERTICAL,14);
    gtk_widget_set_margin_start(body,32);gtk_widget_set_margin_end(body,32);
    gtk_widget_set_margin_top(body,23);gtk_widget_set_margin_bottom(body,20);
    add(root,body,1);
    GtkWidget *intro=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,16);
    GtkWidget *copy=gtk_box_new(GTK_ORIENTATION_VERTICAL,6);
    GtkWidget *role=label(agent?"AGENT":"SERVER");style(role,"mint");style(role,"section");
    title=label("");style(title,"title");description=label("");
    gtk_label_set_max_width_chars(GTK_LABEL(description),54);
    add(copy,role,0);add(copy,title,0);add(copy,description,0);
    add(intro,copy,1);add(intro,art(agent?MONITOR:SERVER),0);add(body,intro,0);
    connection=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,12);style(connection,"connection");
    connection_icon=icon("content-loading-symbolic");add(connection,connection_icon,0);
    GtkWidget *details=gtk_box_new(GTK_ORIENTATION_VERTICAL,3);
    state=label("Checking…");style(state,"field-title");add(details,state,0);
    atk_object_set_role(gtk_widget_get_accessible(state),ATK_ROLE_STATUSBAR);
    url=label("");style(url,"address");gtk_label_set_selectable(GTK_LABEL(url),TRUE);
    gtk_label_set_ellipsize(GTK_LABEL(url),PANGO_ELLIPSIZE_MIDDLE);add(details,url,0);
    add(connection,details,1);add(body,connection,0);
    book=gtk_notebook_new();gtk_notebook_set_show_tabs(GTK_NOTEBOOK(book),FALSE);
    gtk_notebook_set_show_border(GTK_NOTEBOOK(book),FALSE);
    GtkWidget *form=gtk_scrolled_window_new(NULL,NULL);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(form),GTK_POLICY_AUTOMATIC,GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_min_content_height(GTK_SCROLLED_WINDOW(form),185);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(form),TRUE);
    gtk_container_add(GTK_CONTAINER(form),book);add(body,form,0);
    layout(agent,h,id,port);
    for(int i=0;i<=page;i++){
        gtk_widget_set_margin_start(nav[i],12);gtk_widget_set_margin_end(nav[i],12);
    }
    GtkWidget *local=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,9);
    add(local,icon("computer-symbolic"),0);add(local,label("Local controls"),0);
    gtk_widget_set_margin_start(local,25);gtk_widget_set_margin_bottom(local,24);
    gtk_box_pack_end(GTK_BOX(rail),local,FALSE,FALSE,0);
    notice=gtk_box_new(GTK_ORIENTATION_VERTICAL,7);style(notice,"notice");
    GtkWidget *feedback=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,8);
    notice_icon=icon("dialog-information-symbolic");add(feedback,notice_icon,0);
    spinner=gtk_spinner_new();gtk_widget_set_no_show_all(spinner,TRUE);
    add(feedback,spinner,0);
    notice_title=label("Status");style(notice_title,"field-title");add(feedback,notice_title,1);
    add(notice,feedback,0);
    notice_pane=gtk_scrolled_window_new(NULL,NULL);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(notice_pane),GTK_POLICY_NEVER,GTK_POLICY_AUTOMATIC);
    gtk_widget_set_size_request(notice_pane,-1,44);
    add(notice,notice_pane,0);add(body,notice,0);
    output=gtk_text_view_new();gtk_text_view_set_editable(GTK_TEXT_VIEW(output),FALSE);
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(output),GTK_WRAP_WORD_CHAR);
    atk_object_set_name(gtk_widget_get_accessible(output),"Current activity");
    gtk_container_add(GTK_CONTAINER(notice_pane),output);
    g_signal_connect(window,"destroy",G_CALLBACK(gtk_main_quit),NULL);
    gtk_widget_show_all(window);navigate(NULL,GINT_TO_POINTER(startPage(names,initial)));
    if(!agent)gateway_controls(FALSE,FALSE,"");
    g_timeout_add(250,tick,NULL);gtk_main();
}
