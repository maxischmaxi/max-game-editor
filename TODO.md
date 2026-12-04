# TODO

- With several cameras around a prefab its models and its impostor overlap for a moment where the cameras disagree. Exact switching needs ranges per view.
- A custom shader that moves vertices is baked without that in the normals of an impostor.
- Nothing of the impostor bake has run on a GPU yet: check colours, normals, the card that lies flat and custom shaders in the editor.

## max prompts

- wenn ich den export starte also rechts oben im editor auf export drücke und ein ziel auswähle dann häng das ui kurz. ich kann mir vorstellen dass der export im main thread ausgeführt wird und deshalb das UI blockiert. deshalb will ich jetzt dass wir den export in einen thread auslagern wenn das geht und ich möchte ganz unten im editor eine loading bar "exporting..." haben die den status des exports also die % zahl anzeigt
- bitte schau dir auf dem animation tab den clips tab an. clips kann man nicht löschen oder rechtsclicken. ich will den clips tab und den bones tab praktisch genau so wie den hirarchy tab unter scene haben, also sowohl ui/ux mäßig als auch was sinnvolle kontext menü aktionen angeht usw. und bitte als zweiten step überarbeite den hierarchy tab, ich möchte das jedes elemen das ein sub element hat, auch wenn es nur ein collider ist. übrigens frage ich mich, wenn ich einer empty node ein model hinzufüge, einen collider, ein rigid body, warum ist nur der collider in der hierarchy angezeigt? sollte nicht vielleicht entweder alles oder nichts davon im tree angezeigt werden weil es ja nur eine art "property" ist?
- bitte prüfe mal den editor, wir haben an verschiedenen stellen soweit ich weiß app interne dialoge, fenster die keine echten fenster sind sondern nur so ne art popup im editor selbst. das möchte ich nicht haben bzw anders lösen. wo es sinn macht soll ein echtes child window gespawned werden, wo es mehr sinn macht das innerhalb der app anders darzustellen will ich das anders dargestellt haben. ich will dass wir das überall in der gesamten app glatt ziehen und ein einheitliches ui/ux haben.
- context: ich möchte jetzt das start fenster überarbeiten. dort wird ja bereits das "recent project" von mir angezeigt, ich will jetzt aber gleichzeitig auch das man neue projekte anlegen kann und dort ein paar vorlagen bzw templates hinterlegt werden. ich möchte ein 3d beispiel mit einer szene aus simplen objekten, ich möchte ein 2d beispiel, ich möchte das man "blank" auswählen kann und vielleicht findest du noch ein paar coole ideen für tempaltes. die projekt auswahl am anfang soll außerdem professionalisiert überarbeitet und an unser ui/ux angepasst werden. ich möchte außerdem das es immer ein kleines fenster ist das floated, auch wenn ich bspw wie hier in hyprland einen tiling window manager habe und ich will das es unter macos und windows genau so funktioniert. außerdem will ich das wenn wir von startup fenster zum editor übergehen das wir eine ladeanimation im startup fenster haben mit ladebalken, sodass also das projekt vorgeladen wird und erst wenn alle ressourcen fertig geladen, shader compiled etc wurden dann soll der editor aufgehen.

  damit sind wir fertig geworden aber:
  bekannte kleinigkeiten

- das filterfeld wird auch bei leerer projektliste angezeigt, und sein rahmen ist kaum sichtbar.
- unter wayland kommt die warnung Couldn't get monitor selected with: Primary. sie ist harmlos, hyprland zentriert das fenster selbst.
- das vorschaubild der terrain-insel ist recht blass, greybox und physics sind etwas tief angeschnitten.
